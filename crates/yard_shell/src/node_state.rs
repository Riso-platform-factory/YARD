//! Per-node and shell container state persisted across runs.

use gpui::{AnyView, App, Global, Window};
use std::{
    any::TypeId,
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use yard_layout::{ComponentId, Node, NodeId};
use yard_migrate::LoadStatus;
use yard_paths::write_atomic;
use yard_state::{self as state_format, SavedNode, WindowStates};

use super::save_queue::{OnQuit, SaveQueue, SaveReason, Write};
use super::shell::{
    NodeView, Registry, SavedFiles, StateRegistration, TabsView, WindowFrame, WindowState,
    component_of, quiet_owner_scope, record_saved_file, session_window_state, skip_saved_file,
    try_window_state, window_state,
};

pub(super) const STATE_SAVE_DELAY: Duration = Duration::from_millis(300);
pub(super) const STATE_SAVE_MAX_WAIT: Duration = Duration::from_secs(2);

struct StateFile {
    path: PathBuf,
    pending: VecDeque<WindowStates>,
    windows: Vec<gpui::AnyWindowHandle>,
    last_closed: RefCell<Option<WindowStates>>,
    saves: SaveQueue,
}

impl Global for StateFile {}

/// Reads the node states for startup and saves to the same file at quit.
pub fn set_state_file(cx: &mut App, file: PathBuf) {
    cx.default_global::<SavedFiles>();
    let pending = read_state_file(cx, &file).into();
    if cx.try_global::<StateFile>().is_some() {
        let state_file = cx.global_mut::<StateFile>();
        state_file.path = file;
        state_file.pending = pending;
        return;
    }
    let saves = SaveQueue::new(
        cx,
        STATE_SAVE_DELAY,
        Some(STATE_SAVE_MAX_WAIT),
        OnQuit::Snapshot,
        capture_state,
    );
    cx.set_global(StateFile {
        path: file,
        pending,
        windows: Vec::new(),
        last_closed: RefCell::default(),
        saves,
    });
}

/// The calling view's state changed: save the states soon.
pub fn state_changed(cx: &mut App) {
    tracing::trace!("state changed");
    if cx
        .try_global::<StateFile>()
        .is_some_and(|file| file.last_closed.borrow().is_none())
    {
        queue_state_save(cx);
    }
}

/// Schedules a state save for the kept window when the app stays alive.
pub fn save_closed_window_state(cx: &mut App) {
    if cx
        .try_global::<StateFile>()
        .is_some_and(|file| file.last_closed.borrow().is_some())
    {
        queue_state_save(cx);
    }
}

fn queue_state_save(cx: &App) {
    let saves = &cx.global::<StateFile>().saves;
    if !saves.quitting() && !saves.waiting() && saves.writing() {
        tracing::debug!("state save queued");
    }
    saves.changed(cx);
}

fn read_state_file(cx: &App, file: &Path) -> Vec<WindowStates> {
    let _group = tracing::info_span!("state-restore", file = %file.display()).entered();
    let loaded = state_format::load_state(file);
    record_saved_file(cx, file, &loaded);
    if loaded.status == LoadStatus::Missing {
        tracing::debug!("no saved state");
    }
    if let Some(windows) = &loaded.value {
        tracing::debug!(
            windows = windows.len(),
            nodes = windows.iter().map(BTreeMap::len).sum::<usize>(),
            "read"
        );
    }
    loaded.value.unwrap_or_default()
}

/// Discards the pending node state of a saved window that could not be opened.
pub fn discard_next_window_state(cx: &mut App) {
    if cx.try_global::<StateFile>().is_some() {
        cx.global_mut::<StateFile>().pending.pop_front();
        tracing::debug!("discarded skipped window state");
    }
}

/// Opaque saved node state for one window restored during startup.
#[derive(Clone, Default)]
#[doc(hidden)]
pub struct SavedWindowState(pub(super) WindowStates);

/// Take all startup state before opening any windows. Entries beyond the
/// saved session belong to no window and drop with the iterator.
#[doc(hidden)]
pub fn take_startup_window_states(cx: &mut App) -> impl Iterator<Item = SavedWindowState> + use<> {
    let states = if cx.has_global::<StateFile>() {
        std::mem::take(&mut cx.global_mut::<StateFile>().pending)
    } else {
        VecDeque::new()
    };
    states.into_iter().map(SavedWindowState)
}

pub(super) fn state_window_opened(
    cx: &mut App,
    handle: gpui::AnyWindowHandle,
    from_session: bool,
    main: bool,
    explicit_state: Option<WindowStates>,
) -> WindowStates {
    if cx.try_global::<StateFile>().is_none() {
        return WindowStates::new();
    }
    let state_file = cx.global_mut::<StateFile>();
    let last_closed = state_file.last_closed.get_mut().take();
    let pending = if let Some(explicit) = explicit_state {
        explicit
    } else if from_session {
        last_closed
            .or_else(|| state_file.pending.pop_front())
            .unwrap_or_default()
    } else if main {
        let first = state_file.pending.pop_front().unwrap_or_default();
        state_file.pending.clear();
        first
    } else {
        WindowStates::new()
    };
    state_file.windows.push(handle);
    pending
}

pub(super) fn close_session_window(cx: &mut App, id: gpui::WindowId) {
    let Some(quitting) = cx
        .try_global::<StateFile>()
        .map(|state_file| state_file.saves.quitting())
    else {
        super::session::window_closed(cx, id);
        return;
    };
    if !quitting {
        cx.global_mut::<StateFile>()
            .windows
            .retain(|window| window.window_id() != id);
    }
    let kept = super::session::window_closed(cx, id);
    let saved = (kept && !quitting)
        .then(|| session_window_state(cx, id))
        .flatten()
        .map(|state| {
            // The view is going away, but another window can open before quit.
            // Keep its state without opening a save group until there is a write.
            StateCapture::prepare(cx, id, state).read(cx)
        });
    let file = cx.global_mut::<StateFile>();
    if let Some(saved) = saved {
        *file.last_closed.get_mut() = Some(saved);
    }
    if file.last_closed.get_mut().is_some() {
        file.saves.cancel();
    } else {
        state_changed(cx);
    }
}

fn capture_state(cx: &mut App, reason: SaveReason) -> Option<Write> {
    let path = cx.global::<StateFile>().path.clone();
    if skip_saved_file(cx, &path, || {
        tracing::info_span!("state-save", reason = reason.as_str())
    }) {
        return None;
    }
    let state_file = cx.global_mut::<StateFile>();
    let handles = if reason == SaveReason::Quit {
        std::mem::take(&mut state_file.windows)
    } else {
        state_file.windows.clone()
    };
    let last_closed = if reason == SaveReason::Quit {
        state_file.last_closed.get_mut().take()
    } else {
        state_file.last_closed.borrow().clone()
    };
    let (group, states) = if let Some(saved) = last_closed {
        let group = tracing::info_span!(
            "state-save",
            windows = 1usize,
            nodes = saved.len(),
            reason = reason.as_str(),
        );
        (group, vec![saved])
    } else {
        let windows = handles
            .into_iter()
            .filter_map(|handle| {
                let id = handle.window_id();
                handle
                    .update(cx, |_, _, cx| {
                        let state = session_window_state(cx, id)?;
                        Some(StateCapture::prepare(cx, id, state))
                    })
                    .ok()
                    .flatten()
            })
            .collect::<Vec<_>>();
        let group = tracing::info_span!(
            "state-save",
            windows = windows.len(),
            nodes = windows.iter().map(StateCapture::len).sum::<usize>(),
            reason = reason.as_str(),
        );
        let states = group.in_scope(|| {
            windows
                .into_iter()
                .map(|capture| capture.read(cx))
                .collect()
        });
        (group, states)
    };
    Some(Box::new(move || {
        let _group = group.entered();
        let text = state_format::encode(&states);
        if write_atomic(&path, text.as_bytes()).is_err() {
            return false;
        }
        tracing::debug!("saved");
        true
    }))
}

struct StateCapture {
    window: gpui::WindowId,
    owner: Rc<RefCell<WindowState>>,
    waiting: WindowStates,
    views: Vec<(NodeId, ComponentId, AnyView, StateRegistration)>,
    wrong_types: Vec<NodeId>,
}

impl StateCapture {
    // Determine the fields of the save span before calling any component's save_state.
    fn prepare(cx: &App, window: gpui::WindowId, owner: Rc<RefCell<WindowState>>) -> Self {
        let registry = cx.global::<Registry>();
        let mut capture = Self {
            window,
            owner: owner.clone(),
            waiting: WindowStates::new(),
            views: Vec::new(),
            wrong_types: Vec::new(),
        };
        let state = owner.borrow();
        capture.waiting = state.pending_states.clone();
        let tree = state.tree.borrow();
        for (node, view) in state.views.borrow().iter() {
            if node.as_str().contains('@') {
                continue;
            }
            let Some(component) = component_of(tree.current(), node) else {
                continue;
            };
            let Some(registration) = registry.states.get(component) else {
                continue;
            };
            let wrapped = view
                .clone()
                .downcast::<NodeView>()
                .expect("the registry stores node views");
            let view = &wrapped.read(cx).view;
            if view.entity_type() != registration.view_type {
                capture.waiting.remove(node.as_str());
                capture.wrong_types.push(node.clone());
            } else if !capture.waiting.contains_key(node.as_str()) {
                capture
                    .views
                    .push((node.clone(), component.clone(), view.clone(), *registration));
            }
        }
        capture
    }

    fn len(&self) -> usize {
        self.waiting.len() + self.views.len()
    }

    fn read(self, cx: &App) -> WindowStates {
        let _group = tracing::info_span!("state-capture", window = self.window.as_u64()).entered();
        let _window = quiet_owner_scope(self.window, cx);
        for node in &self.wrong_types {
            wrong_state_view(node, &self.owner.borrow());
        }
        let mut saved = self.waiting;
        for (node, component, view, registration) in self.views {
            saved.insert(
                node.to_string(),
                SavedNode {
                    component: component.to_string(),
                    state: (registration.save)(&view, cx),
                },
            );
        }
        saved
    }
}

fn wrong_state_view(node: &NodeId, state: &WindowState) {
    if state.state_errors.borrow_mut().insert(node.clone()) {
        log::error!("view of node {node} is not the type that gives its state");
    }
    tracing::trace!(%node, "view is not the type that gives its state");
}

pub(super) fn restore_view_state(node: &Node, view: &AnyView, window: &mut Window, cx: &mut App) {
    let state = window_state(cx);
    let registration = cx.global::<Registry>().states.get(&node.component).copied();
    let (registration, saved) = {
        let mut state = state.borrow_mut();
        if registration.is_some_and(|registration| registration.view_type != view.entity_type()) {
            wrong_state_view(&node.id, &state);
            state.pending_states.remove(node.id.as_str());
            return;
        }
        let Some(saved) = state.pending_states.get(node.id.as_str()) else {
            return;
        };
        if saved.component != node.component.as_str() {
            tracing::debug!(node = %node.id, saved = %saved.component, component = %node.component, "state skipped");
            state.pending_states.remove(node.id.as_str());
            return;
        }
        let Some(registration) = registration else {
            tracing::debug!(node = %node.id, component = %node.component, "state waiting: component has no state registration");
            return;
        };
        let saved = state.pending_states.remove(node.id.as_str()).unwrap();
        (registration, saved)
    };
    (registration.restore)(view, saved.state, window, cx);
    tracing::debug!(node = %node.id, "state given");
}

/// The shell keeps the state of its own containers as an extension keeps a
/// node's: the tab a tabs container shows, and the node that fills the window.
pub(super) fn register_shell_states(cx: &mut App) {
    let shell_states = [
        (
            "yard.tabs",
            StateRegistration {
                view_type: TypeId::of::<TabsView>(),
                save: |view, cx| {
                    let tabs = view
                        .clone()
                        .downcast::<TabsView>()
                        .expect("checked state view type");
                    let tabs = tabs.read(cx);
                    let selected = tabs
                        .pending
                        .as_deref()
                        .or(tabs.selected.as_ref().map(NodeId::as_str));
                    serde_json::json!({ "selected": selected })
                },
                restore: |view, state, _, cx| {
                    let tabs = view
                        .clone()
                        .downcast::<TabsView>()
                        .expect("checked state view type");
                    tabs.update(cx, |tabs, _| {
                        if let Some(saved) = read_view_state(&tabs.node, &state, "selected") {
                            tabs.pending = saved;
                        }
                    });
                },
            },
        ),
        (
            "yard.window",
            StateRegistration {
                view_type: TypeId::of::<WindowFrame>(),
                save: |_, cx| {
                    let zoomed =
                        try_window_state(cx).and_then(|state| state.borrow().zoomed.clone());
                    serde_json::json!({ "zoomed": zoomed.as_ref().map(NodeId::as_str) })
                },
                restore: |_, state, _, cx| {
                    let node = NodeId::parse("window").unwrap();
                    if let Some(given) = read_view_state(&node, &state, "zoomed") {
                        window_state(cx).borrow_mut().given_zoom = Some(given);
                    }
                },
            },
        ),
    ];
    for (component, registration) in shell_states {
        let component = ComponentId::parse(component).unwrap();
        let registry = cx.default_global::<Registry>();
        if registry.states.contains_key(&component) {
            continue;
        }
        let _group = tracing::info_span!("state-register", component = %component).entered();
        registry.states.insert(component, registration);
        tracing::debug!("registered");
    }
}

/// Reads `{"<key>": "<node ID>" | null}`; `None` when it cannot be read,
/// after a warning, so that the default is kept.
fn read_view_state(node: &NodeId, state: &serde_json::Value, key: &str) -> Option<Option<String>> {
    let read = match state.get(key) {
        Some(serde_json::Value::Null) => Some(None),
        Some(serde_json::Value::String(value)) => Some(Some(value.clone())),
        _ => None,
    };
    if read.is_none() {
        log::warn!("the saved state of node {node} cannot be read: {state}");
    }
    read
}
