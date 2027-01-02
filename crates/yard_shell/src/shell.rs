//! Component factories and the root view kept by the main window.

use super::extension_store::{extension_store, store_changed, valid_store_key};
use super::menu_bar::WindowMenuBar;
use super::node_state::{
    close_session_window, register_shell_states, restore_view_state, state_changed,
    state_window_opened,
};
use super::save_queue::{OnQuit, SaveQueue, SaveReason, Write};
use super::session::SessionWindow;
use super::window_bounds::WindowPlacement;

#[cfg(any(debug_assertions, feature = "test-support"))]
mod debug;
#[cfg(any(debug_assertions, feature = "test-support"))]
pub use debug::debug_drop_target_searches;

mod frame_timing;
mod item_menu;
pub(super) mod items;
pub use items::{Bar, Click, End, Item, PopupView, Side};
pub(super) mod pages;
mod pane_cleanup;
mod pane_keys;
pub use pages::{
    Page, PageBars, PageClose, Tab, Tabs, Zone, open_pages, page_is_visible, set_startup_pages,
};
pub(super) mod side_bars;
pub use side_bars::*;
mod system_info;
mod tab_close;
mod tab_history;
mod tab_menu;
pub(crate) mod window_activation;
pub use system_info::set_product;
use tab_history::TabHistory;
pub use yard_ui::text_input::history_actions::{Redo, Undo};

macro_rules! layout_actions {
    ($($action:ident),+ $(,)?) => {
        gpui::actions!(yard, [$($action),+]);

        #[derive(Clone, Copy)]
        enum LayoutAction {
            $($action),+
        }

        impl LayoutAction {
            fn name(self) -> &'static str {
                match self {
                    $(Self::$action => stringify!($action)),+
                }
            }

            fn boxed(self) -> Box<dyn Action> {
                match self {
                    $(Self::$action => Box::new($action)),+
                }
            }
        }

        fn node_layout_actions(node: Stateful<Div>, cx: &Context<NodeView>) -> Stateful<Div> {
            node$(.on_action(cx.listener(|view, _: &$action, window, cx| {
                layout_action(LayoutAction::$action, Some(&view.node), window, cx);
            })))+
        }

        fn root_layout_actions(root: Stateful<Div>) -> Stateful<Div> {
            root$(.on_action(|_: &$action, window, cx| {
                layout_action(LayoutAction::$action, None, window, cx);
            }))+
        }
    };
}

layout_actions!(
    ToggleZoom,
    Hide,
    SelectNextTab,
    SelectPreviousTab,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    SplitLeft,
    SplitRight,
    SplitUp,
    SplitDown,
    MoveTabLeft,
    MoveTabRight,
    MoveTabUp,
    MoveTabDown,
    GrowPaneWidth,
    ShrinkPaneWidth,
    GrowPaneHeight,
    ShrinkPaneHeight,
    ResetPaneSizes,
);

gpui::actions!(
    yard,
    [
        FocusNext,
        FocusPrevious,
        FocusToast,
        NewWindow,
        CopySystemInfo,
        CopyFrameTiming,
        IncreaseInterfaceSize,
        DecreaseInterfaceSize,
        ResetInterfaceSize,
        ToggleThemeMode
    ]
);

gpui::actions!(
    yard,
    [
        Dismiss,
        SelectNextPage,
        SelectPreviousPage,
        ClosePage,
        CloseTab,
        ReopenClosedTab
    ]
);
gpui::actions!(yard, [Quit, ShowApp]);
gpui::actions!(yard, [OpenRecent]);
gpui::actions!(yard, [Minimize, Zoom, ToggleFullScreen, ToggleAlwaysOnTop]);
#[cfg(target_os = "macos")]
gpui::actions!(yard, [HideApp, HideOthers, ShowAll]);
use gpui::{
    A11ySubtreeBuilder, AccessibleAction, Action, Along, AnyEntity, AnyView, App, AppContext, Axis,
    Bounds, Context, DefiniteLength, Div, Element, ElementId, Entity, FocusHandle, Global,
    GlobalElementId, InspectorElementId, InteractiveElement, IntoElement,
    KeyBindingContextPredicate, LayoutId, Menu, MenuItem, ParentElement, Pixels, Point, Rems,
    Render, Role, ScrollEvent, ScrollHandle, SharedString, Size, Stateful,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, canvas, div,
    prelude::FluentBuilder,
};
use std::{
    any::{TypeId, type_name},
    cell::{Cell, OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::Arc,
    time::Duration,
};
use tracing::Instrument as _;
use yard_layout::Layers;
use yard_layout::{Applied, ComponentId, Node, NodeId, Operation, Position, Props, SlotName, Tree};
use yard_layout::{encode, load_saved};
use yard_migrate::{LoadStatus, Loaded};
use yard_state::WindowStates;
pub use yard_ui::{CloseWindow, text_input};

/// A read-only snapshot of one node in the extension's layout tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeInfo {
    pub id: SharedString,
    pub depth: usize,
    pub slot: Option<SharedString>,
    pub component: SharedString,
    pub extension: SharedString,
    pub props: serde_json::Value,
    pub hidden: bool,
    pub origin: Origin,
}

/// The layer that introduced a node, or the item key of a runtime copy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Default,
    NamedLayout(SharedString),
    UserLayer,
    Copy(SharedString),
}

type WindowOpener = Rc<dyn Fn(&mut App)>;
type AppActionHandler = Rc<dyn Fn(&dyn Action, &mut App)>;
type UrlHandler = Rc<dyn Fn(&str, &mut App)>;
pub(crate) type FileHandler = Rc<dyn Fn(&[PathBuf], &mut App)>;

#[derive(Default)]
struct AppActionHandlers(BTreeMap<TypeId, AppActionHandler>);

impl Global for AppActionHandlers {}

pub(crate) struct CloseRequestHook {
    pub(crate) close_window: fn(gpui::AnyWindowHandle, &mut App),
    pub(crate) quit: fn(&mut App),
}

impl Global for CloseRequestHook {}

type LayoutObserver = Rc<dyn Fn(&mut Window, &mut App)>;
type LayoutObservers = Rc<RefCell<BTreeMap<u64, LayoutObserver>>>;

fn inspect_state(layout_state: &WindowState) -> Vec<NodeInfo> {
    fn visit(
        layout_state: &WindowState,
        tree: &Tree,
        node: &Node,
        depth: usize,
        slot: Option<&SlotName>,
        out: &mut Vec<NodeInfo>,
    ) {
        let origin = if node.id.as_str().contains('@') {
            Origin::Copy(node.id.as_str().split_once('@').unwrap().1.to_owned().into())
        } else if layout_state.tree.borrow().user_layer().iter().any(|operation| {
            matches!(operation, Operation::Add { node: added, .. } if added.id == node.id)
        }) {
            Origin::UserLayer
        } else if layout_state.named_nodes.contains(&node.id) {
            Origin::NamedLayout(layout_state.shown_layout.clone())
        } else {
            Origin::Default
        };
        out.push(NodeInfo {
            id: node.id.to_string().into(),
            depth,
            slot: slot.map(|slot| slot.to_string().into()),
            component: node.component.to_string().into(),
            extension: node.extension.clone().into(),
            props: if node.props.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::Object(node.props.clone())
            },
            hidden: hidden(tree, &node.id),
            origin,
        });
        if node.id.as_str().contains('@') {
            return;
        }
        for (slot, children) in tree.slots(&node.id) {
            for child in children {
                visit(layout_state, tree, child, depth + 1, Some(slot), out);
            }
            if let Some(copies) = layout_state
                .item_children
                .borrow()
                .get(&(node.id.clone(), slot.to_string()))
            {
                for id in copies {
                    if let Some(copy) = layout_state
                        .nodes
                        .records
                        .borrow()
                        .get(id)
                        .and_then(|node| node.copy.as_ref())
                    {
                        visit(layout_state, tree, copy, depth + 1, Some(slot), out);
                    }
                }
            }
        }
    }
    let mut nodes = Vec::new();
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let tree = layers.current();
    if let Some(root) = layout_state
        .extension_root
        .as_ref()
        .and_then(|id| node_of(tree, id))
    {
        visit(layout_state, tree, root, 0, None, &mut nodes);
    }
    nodes
}

/// Returns the body layout of `window`, including hidden nodes and item-slot copies.
pub fn inspect(window: &Window, cx: &App) -> Vec<NodeInfo> {
    let Some(state_handle) = query_state(window, cx) else {
        return Vec::new();
    };
    let nodes = inspect_state(&state_handle.borrow());
    tracing::trace!(nodes = nodes.len(), "layout inspected");
    nodes
}

/// The layout the extensions declared, which a new window starts from.
pub fn default_layout(cx: &App) -> Vec<NodeInfo> {
    let nodes = cx
        .try_global::<Registry>()
        .map(|registry| inspect_state(&registry.default.borrow()))
        .unwrap_or_default();
    tracing::trace!(nodes = nodes.len(), "default layout inspected");
    nodes
}

/// Observes completed layout changes of `window` until the subscription is dropped.
pub fn observe_layout(
    window: &Window,
    cx: &mut App,
    f: impl Fn(&mut Window, &mut App) + 'static,
) -> Subscription {
    let Some(state_handle) = query_state(window, cx) else {
        return Subscription::new(|| {});
    };
    let mut state = state_handle.borrow_mut();
    let id = state.next_layout_observer;
    state.next_layout_observer += 1;
    state.layout_observers.borrow_mut().insert(id, Rc::new(f));
    let observers = Rc::downgrade(&state.layout_observers);
    Subscription::new(move || {
        if let Some(observers) = observers.upgrade() {
            observers.borrow_mut().remove(&id);
        }
    })
}

fn notify_layout(state: &Rc<RefCell<WindowState>>, cx: &mut App) {
    let (handle, observers) = {
        let state = state.borrow();
        let Some((handle, _)) = state.item_window.as_ref() else {
            return;
        };
        (*handle, state.layout_observers.clone())
    };
    let ids = observers.borrow().keys().copied().collect::<Vec<_>>();
    if ids.is_empty() {
        return;
    }
    tracing::debug!(count = ids.len(), "layout observers");
    cx.defer(move |cx| {
        // The window may already have closed.
        handle
            .update(cx, |_, window, cx| {
                for id in ids {
                    let callback = observers.borrow().get(&id).cloned();
                    if let Some(callback) = callback {
                        callback(window, cx);
                    }
                }
            })
            .ok();
    });
}

type NamedLayoutFiles = Rc<dyn Fn(&str) -> PathBuf>;

/// Operations recorded by an extension for a named layout.
#[derive(Clone)]
pub struct NamedLayout {
    extension: String,
    operations: Vec<Result<Operation, String>>,
}

impl NamedLayout {
    pub fn add(&mut self, node: &str, component: &str, parent: &str, slot: &str) {
        self.record_add(node, component, parent, slot, Ok(Props::new()));
    }

    pub fn add_with_props(
        &mut self,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
        props: impl serde::Serialize,
    ) {
        self.record_add(node, component, parent, slot, encode_props(props));
    }

    fn record_add(
        &mut self,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
        props: Result<Props, String>,
    ) {
        self.operations.push((|| {
            Ok(Operation::Add {
                node: Node {
                    id: NodeId::parse(node).map_err(|error| error.to_string())?,
                    component: ComponentId::parse(component).map_err(|error| error.to_string())?,
                    extension: self.extension.clone(),
                    props: props?,
                },
                parent: operation_id(parent).map_err(|error| error.to_string())?,
                slot: SlotName::parse(slot).map_err(|error| error.to_string())?,
                at: Position::Last,
            })
        })());
    }

    pub fn remove(&mut self, node: &str) {
        self.operations.push(
            operation_id(node)
                .map(|node| Operation::Remove { node })
                .map_err(|error| error.to_string()),
        );
    }

    pub fn move_node(&mut self, node: &str, parent: &str, slot: &str, index: usize) {
        self.operations.push((|| {
            Ok(Operation::Move {
                node: operation_id(node).map_err(|error| error.to_string())?,
                parent: operation_id(parent).map_err(|error| error.to_string())?,
                slot: SlotName::parse(slot).map_err(|error| error.to_string())?,
                at: Position::Index(index),
            })
        })());
    }

    pub fn set_hidden(&mut self, node: &str, hidden: bool) {
        self.operations.push(
            operation_id(node)
                .map(|node| Operation::SetHidden { node, hidden })
                .map_err(|error| error.to_string()),
        );
    }

    pub fn set_props(&mut self, node: &str, props: impl serde::Serialize) {
        self.operations.push((|| {
            Ok(Operation::SetProps {
                node: operation_id(node).map_err(|error| error.to_string())?,
                props: encode_props(props)?,
            })
        })());
    }
}

/// Names the user-layer file for each registered named layout.
pub fn set_named_layout_files(cx: &mut App, file: impl Fn(&str) -> PathBuf + 'static) {
    cx.default_global::<SavedFiles>();
    cx.default_global::<Registry>().named_layout_files = Some(Rc::new(file));
    check_open_layout_file(cx);
    tracing::debug!("named layout files set");
}

/// Returns the layout shown by the window.
pub fn shown_layout(cx: &App, window: &Window) -> SharedString {
    let Some(state) = state_of(window.window_handle().window_id(), cx) else {
        tracing::info!("no window");
        return "yard.default".into();
    };
    state.borrow().shown_layout.clone()
}

fn layout_path(registry: &Registry, layout_state: &WindowState) -> Option<PathBuf> {
    if !layout_state.main {
        return None;
    }
    layout_file_for(registry, &layout_state.shown_layout)
}

fn layout_file_for(registry: &Registry, name: &str) -> Option<PathBuf> {
    if name == "yard.default" {
        registry.layout_file.clone()
    } else {
        registry.named_layout_files.as_ref().map(|file| file(name))
    }
}

fn layout_operation(operation: &Operation) -> (&'static str, &NodeId) {
    match operation {
        Operation::Add { node, .. } => ("add", &node.id),
        Operation::Remove { node } => ("remove", node),
        Operation::Move { node, .. } => ("move", node),
        Operation::SetHidden { node, hidden: true } => ("hide", node),
        Operation::SetHidden {
            node,
            hidden: false,
        } => ("show", node),
        Operation::SetProps { node, .. } => ("props", node),
    }
}

fn retired_anchor(id: &str) -> bool {
    matches!(
        id,
        "yard-workbench"
            | "yard-workbench-center"
            | "yard-editor-area"
            | "yard-panel"
            | "yard-primary-side-bar"
            | "yard-secondary-side-bar"
            | "yard-activity-bar"
    )
}

#[derive(Default)]
struct RetiredReplay(BTreeSet<NodeId>);

impl RetiredReplay {
    fn rejects(&mut self, tree: &Tree, operation: &Operation) -> bool {
        let (_, node) = layout_operation(operation);
        let retired = |node: &NodeId| {
            retired_anchor(node.as_str())
                || (self.0.contains(node) && node_of(tree, node).is_none())
        };
        match operation {
            Operation::Add { parent, at, .. } => {
                if retired(parent) || is_bar(parent) || retired_position(at, retired) {
                    if node_of(tree, node).is_none() {
                        self.0.insert(node.clone());
                    }
                    true
                } else {
                    retired_anchor(node.as_str())
                }
            }
            Operation::Remove { .. } => {
                let skip = retired(node);
                self.0.remove(node);
                skip
            }
            Operation::Move { parent, at, .. } => {
                retired(node) || retired(parent) || is_bar(parent) || retired_position(at, retired)
            }
            _ => retired(node),
        }
    }

    fn end_retirement_for_add(&mut self, operation: &Operation) {
        if let Operation::Add { node, .. } = operation {
            self.0.remove(&node.id);
        }
    }

    fn skip(&mut self, state: &WindowState, operation: &Operation) -> bool {
        if !self.rejects(state.tree.borrow().current(), operation) {
            return false;
        }
        let (op, node) = layout_operation(operation);
        let reason = match operation {
            Operation::Add { parent, .. } | Operation::Move { parent, .. } if is_bar(parent) => {
                RuleError::Bar.to_string()
            }
            _ => "window layout anchor removed".into(),
        };
        tracing::info!(op, node = node.as_str(), reason, "skipped");
        true
    }
}

fn retired_position(at: &Position, retired: impl Fn(&NodeId) -> bool) -> bool {
    matches!(at, Position::Before(node) | Position::After(node) if retired(node))
}

fn refuse_retired_id(node: &str) -> bool {
    if retired_anchor(node) {
        tracing::info!("retired window layout anchor id is reserved");
        return true;
    }
    false
}

fn apply_replayed_operation(
    cx: &App,
    state: &WindowState,
    extension: &str,
    operation: &Operation,
    retired: &mut RetiredReplay,
) -> Result<Applied, String> {
    layout_rule(
        cx.global::<Registry>(),
        state,
        state.tree.borrow().current(),
        extension,
        operation,
    )
    .map_err(|error| error.to_string())?;
    let applied = state
        .tree
        .borrow_mut()
        .apply(operation.clone())
        .map_err(|error| error.to_string())?;
    retired.end_retirement_for_add(operation);
    Ok(applied)
}

fn apply_named_layout(
    state: &Rc<RefCell<WindowState>>,
    cx: &mut App,
    named: NamedLayout,
    retired: &mut RetiredReplay,
) {
    for operation in named.operations {
        let operation = match operation {
            Ok(operation) => operation,
            Err(reason) => {
                tracing::info!(reason, "skipped");
                continue;
            }
        };
        let (_, node) = layout_operation(&operation);
        if retired.skip(&state.borrow(), &operation) {
            continue;
        }
        let node = node.clone();
        let applied =
            apply_replayed_operation(cx, &state.borrow(), &named.extension, &operation, retired);
        match applied {
            Ok(Applied::Added) => {
                state.borrow_mut().named_nodes.insert(node);
            }
            Ok(_) => {}
            Err(error) => tracing::info!(node = %node, reason = %error, "skipped"),
        }
    }
}

/// A placement that needs both props and a position. `props` is `Null` for
/// no props, or an object.
pub struct Placement {
    pub props: serde_json::Value,
    pub at: Position,
}

/// The sizes a component declares, in rems: the smallest it may be made, and
/// optionally the size it starts at along a split.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SizeHints {
    pub min: Size<Rems>,
    pub preferred: Size<Option<Rems>>,
}

/// A component view that can be told updated props.
pub trait PropsView<P>: Render {
    fn set_props(&mut self, props: P, cx: &mut Context<Self>);
}

/// A component view that supplies its tab title and optional icon.
pub trait Titled: Render {
    fn title(&self, cx: &App) -> SharedString;
    fn icon(&self, _cx: &App) -> Option<yard_ui::IconName> {
        None
    }
    /// Whether the view holds work that is not saved.
    fn edited(&self, _cx: &App) -> bool {
        false
    }
}

impl Titled for yard_ui::CardScroll {
    fn title(&self, cx: &App) -> SharedString {
        self.title(cx)
    }
}

/// The state a node gives to the shell when quitting and receives on creation.
pub trait NodeState: Render {
    fn save_state(&self, cx: &App) -> serde_json::Value;
    fn restore_state(
        &mut self,
        state: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
}

#[derive(Clone, Copy)]
pub(super) struct StateRegistration {
    pub(super) view_type: TypeId,
    pub(super) save: fn(&AnyView, &App) -> serde_json::Value,
    pub(super) restore: fn(&AnyView, serde_json::Value, &mut Window, &mut App),
}

type TitleReader =
    Rc<dyn Fn(&AnyView, &App) -> Option<(SharedString, Option<yard_ui::IconName>, bool)>>;

/// A component view that can say it has nothing to show now.
pub trait Emptiable: Render {
    fn is_empty(&self, cx: &App) -> bool;
}

type EmptyReader = Rc<dyn Fn(&AnyView, &App) -> Option<bool>>;

type ActionHandler = Rc<dyn Fn(Div) -> Div>;
type Factory = Rc<dyn Fn(&Node, Slots, &mut Window, &mut App) -> AnyView>;
type Teller = Rc<dyn Fn(&Props, &mut App)>;
type ContextFactory = Rc<dyn Fn(&NodeId, &mut App) -> AnyEntity>;

#[derive(Clone)]
struct Provider {
    model: TypeId,
    name: &'static str,
    create: ContextFactory,
}

/// A model whose stable slug keys define the contents of an item slot.
pub trait Items: 'static {
    fn items(&self) -> Vec<SharedString>;
}

/// An item model whose tabs can be closed and added. Both only ask: what
/// the model does shows when it notifies.
pub trait ItemTabs: Items {
    fn close_item(&mut self, key: &SharedString, window: &mut Window, cx: &mut Context<Self>)
    where
        Self: Sized;
    fn new_item(&mut self, window: &mut Window, cx: &mut Context<Self>)
    where
        Self: Sized;
}

type ItemReader = Rc<dyn Fn(&AnyEntity, &App) -> Vec<SharedString>>;
type ItemCloser = Rc<dyn Fn(&AnyEntity, &SharedString, &mut Window, &mut App)>;
type ItemMaker = Rc<dyn Fn(&AnyEntity, &mut Window, &mut App)>;
/// What a tabs container with item tabs asks its model.
#[derive(Clone)]
struct ItemTabsHooks {
    model: TypeId,
    name: &'static str,
    close: ItemCloser,
    new: ItemMaker,
}
/// The group of an item tab's button while the click is handled, including
/// the effects GPUI runs right after it.
struct ItemGroup {
    serial: u64,
    span: tracing::Span,
    model: gpui::EntityId,
}
type ItemObserver = Rc<dyn Fn(&AnyEntity, &mut Window, &mut App) -> Subscription>;
#[derive(Clone)]
struct ItemDeclaration {
    model: TypeId,
    name: &'static str,
    read: ItemReader,
    observe: ItemObserver,
}
#[derive(Default)]
struct ItemState {
    keys: Vec<SharedString>,
    warned: BTreeSet<String>,
}
type ItemSubscriptions = BTreeMap<(NodeId, String), (gpui::EntityId, Subscription)>;
type ItemWindow = (gpui::AnyWindowHandle, Weak<RefCell<ItemSubscriptions>>);

type ItemChildren = BTreeMap<(NodeId, String), Vec<NodeId>>;

#[derive(Default)]
struct NodeRuntime {
    view: Option<AnyView>,
    copy: Option<Node>,
    contexts: BTreeMap<TypeId, AnyEntity>,
    teller: Option<Teller>,
    focus: Option<Rc<NodeFocus>>,
    bounds: Option<Bounds<Pixels>>,
    emptiness: Option<bool>,
    laid_out: Option<(bool, bool)>,
    failed_view: bool,
    empty_error: bool,
    title_error: bool,
    state_error: bool,
}

// Slots must be able to read their children while the window state is borrowed.
#[derive(Default)]
struct NodeMap {
    records: RefCell<BTreeMap<NodeId, NodeRuntime>>,
}

impl NodeMap {
    fn entry(&self, id: &NodeId) -> std::cell::RefMut<'_, NodeRuntime> {
        std::cell::RefMut::map(self.records.borrow_mut(), |nodes| {
            nodes.entry(id.clone()).or_default()
        })
    }

    fn view(&self, id: &NodeId) -> Option<AnyView> {
        self.records.borrow().get(id)?.view.clone()
    }

    fn has_view(&self, id: &NodeId) -> bool {
        self.records
            .borrow()
            .get(id)
            .is_some_and(|node| node.view.is_some())
    }

    fn focus(&self, id: &NodeId) -> Option<Rc<NodeFocus>> {
        self.records.borrow().get(id)?.focus.clone()
    }

    fn bounds(&self, id: &NodeId) -> Option<Bounds<Pixels>> {
        self.records.borrow().get(id)?.bounds
    }

    fn copies(&self, include: impl Fn(&NodeId) -> bool) -> Vec<NodeId> {
        self.records
            .borrow()
            .iter()
            .filter(|(id, node)| node.copy.is_some() && include(id))
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn has_copy(&self, id: &NodeId) -> bool {
        self.records
            .borrow()
            .get(id)
            .is_some_and(|node| node.copy.is_some())
    }

    fn copy_id(&self, name: &str) -> Option<NodeId> {
        let id = operation_id(name).ok()?;
        self.has_copy(&id).then_some(id)
    }

    fn runtime_id(&self, name: &str) -> Option<NodeId> {
        NodeId::parse(name).ok().or_else(|| self.copy_id(name))
    }

    fn context(&self, id: &NodeId, model: TypeId) -> Option<AnyEntity> {
        self.records.borrow().get(id)?.contexts.get(&model).cloned()
    }

    fn forget_node(&self, id: &NodeId) -> Option<NodeRuntime> {
        self.records.borrow_mut().remove(id)
    }

    fn view_ids(&self) -> BTreeMap<NodeId, gpui::EntityId> {
        self.records
            .borrow()
            .iter()
            .filter_map(|(id, runtime)| {
                let view = runtime.view.as_ref()?;
                Some((id.clone(), view.entity_id()))
            })
            .collect()
    }

    fn retry_failed(&self, retry: impl Fn(&NodeId, Option<&Node>) -> bool) {
        for (id, node) in self.records.borrow_mut().iter_mut() {
            if node.failed_view && retry(id, node.copy.as_ref()) {
                node.failed_view = false;
            }
        }
    }
}

const FRAME_NODES: &[&str] = &["window", "title_bar", "body", "status_bar"];
const FRAME_COMPONENTS: &[&str] = &[
    "yard.window",
    "yard.title_bar",
    "yard.body",
    "yard.status_bar",
];

fn is_frame_node(id: &NodeId) -> bool {
    FRAME_NODES.contains(&id.as_str())
}

fn is_frame_component(id: &ComponentId) -> bool {
    FRAME_COMPONENTS.contains(&id.as_str())
}

fn is_frame_slot(parent: &NodeId, slot: &SlotName) -> bool {
    matches!(
        (parent.as_str(), slot.as_str()),
        ("window", "title_bar" | "body" | "status_bar") | ("body", "children")
    )
}

/// The title bar and the status bar take only items, not nodes.
fn is_bar(parent: &NodeId) -> bool {
    matches!(parent.as_str(), "title_bar" | "status_bar")
}

fn is_in_body(tree: &Tree, id: &NodeId) -> bool {
    has_ancestor(tree, id, "body")
}

fn has_ancestor(tree: &Tree, id: &NodeId, ancestor: &str) -> bool {
    let mut current = id.clone();
    while let Some((parent, _, _, _)) = current_location(tree, &current) {
        if parent.as_str() == ancestor {
            return true;
        }
        current = parent;
    }
    false
}

// GPUI compares the full index path before paint order. Give sibling
// regions distinct path prefixes so all of each region's nested stops stay together.
fn tab_region(index: isize, region: Div) -> Div {
    region.tab_index(index).tab_stop(false).tab_group()
}

pub(super) struct WindowFrame {
    slots: Slots,
    focus: [FocusHandle; 6],
}

impl Render for WindowFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _scope = window_context(window, cx);
        let window_id = window.window_handle().window_id();
        let Some(state) = state_of(window_id, cx) else {
            return div().into_any_element();
        };
        let region =
            |i: usize, element: Div| tab_region(i as isize, element).track_focus(&self.focus[i]);
        let keep_focus =
            |element: Div| element.on_any_mouse_down(|_, window, _| window.prevent_default());
        let [left_width, right_width] = side_bars::widths(cx, window);
        let activity_width = side_bars::activity_width(cx, window);
        // Leave room between both sash hit areas even when the row overflows.
        let body_min = if left_width > Pixels::ZERO && right_width > Pixels::ZERO {
            side_bars::SASH_WIDTH
        } else {
            Pixels::ZERO
        };
        let body = region(
            3,
            div()
                .flex_1()
                .min_w(body_min)
                .h_full()
                .grid()
                .grid_cols(1)
                .grid_rows(1),
        )
        .id("yard-body")
        .debug_selector(|| "yard-body".into())
        .role(Role::Main)
        .map(|body| {
            // The body is named by the page it shows, the root's title for the root.
            let page = pages::top(cx, window_id).and_then(|_| pages::title(cx, window_id));
            let state = state.borrow();
            match (page, state.extension_root.as_ref()) {
                (Some(title), _) => body.aria_label(title),
                // A single main landmark needs no name when its content has no title.
                (None, Some(root))
                    if node_title(&state, root, cx)
                        .is_none_or(|(title, _, _)| title.is_empty()) =>
                {
                    body.aria_label(effective_window_title(window, cx).unwrap_or_default())
                }
                (None, Some(root)) => body.aria_label(tab_title(&state, root, cx).0),
                (None, None) => {
                    body.aria_label(effective_window_title(window, cx).unwrap_or_default())
                }
            }
        })
        .children(self.slots.views("body"));
        let body = yard_ui::production_a11y_element(body.into_element(), |_, _, _, _| Vec::new());
        let title = region(0, yard_ui::v_flex().w_full().flex_none())
            .child(keep_focus(yard_ui::v_flex().w_full()).children(self.slots.views("title_bar")));
        let status = region(5, yard_ui::v_flex().w_full().flex_none())
            .child(keep_focus(yard_ui::v_flex().w_full()).children(self.slots.views("status_bar")));
        let activity = side_bars::activity(window, cx).map(|activity| {
            region(1, div().flex_none().w(activity_width).h_full())
                .child(keep_focus(div().size_full()).child(activity))
        });
        let left = side_bars::panel(SideBar::Left, left_width, window, cx).map(|panel| {
            region(2, div().flex_none().w(left_width).h_full()).child(
                yard_ui::production_a11y_element(panel, |_, _, _, _| Vec::new()),
            )
        });
        let right = side_bars::panel(SideBar::Right, right_width, window, cx).map(|panel| {
            region(4, div().flex_none().w(right_width).h_full()).child(
                yard_ui::production_a11y_element(panel, |_, _, _, _| Vec::new()),
            )
        });
        yard_ui::v_flex()
            .id("window-bars")
            .size_full()
            .child(side_bars::drag_events())
            .child(title)
            .child(
                yard_ui::h_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .min_w(activity_width + left_width + body_min + right_width)
                    .children(activity)
                    .children(left)
                    .child(body)
                    .children(right)
                    .when(left_width > Pixels::ZERO, |row| {
                        row.child(side_bars::sash(
                            SideBar::Left,
                            left_width,
                            activity_width + left_width,
                        ))
                    })
                    .when(right_width > Pixels::ZERO, |row| {
                        row.child(side_bars::sash(SideBar::Right, right_width, right_width))
                    }),
            )
            .children(
                side_bars::config(cx)
                    .includes(Region::StatusBar)
                    .then_some(status),
            )
            .into_any_element()
    }
}

pub(crate) struct ShellUndoRouting {
    pub attach: fn(gpui::Div, &FocusHandle, &Window, &mut App) -> gpui::Div,
}

impl gpui::Global for ShellUndoRouting {}

pub(crate) struct TitleMenuProvider {
    pub attach: fn(yard_ui::TitleBar, &Window, &App) -> yard_ui::TitleBar,
    pub attach_input: fn(gpui::Div) -> gpui::Div,
    pub menus_changed: fn(Rc<[gpui::Menu]>, &mut App),
    pub window_activated: fn(&Window, &mut App),
}

impl gpui::Global for TitleMenuProvider {}

/// Requests window activation and suppresses the menu bar's Alt tap during it.
pub fn activate_window(window: &Window, cx: &mut App) {
    crate::menu_bar::restart_activation_guard(window, cx);
    window.activate_window();
}

struct TitleBarFrame {
    node: NodeId,
}

impl Render for TitleBarFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        let mut left = items::elements(window, cx, Bar::Title(Side::Left));
        let mut center = items::elements(window, cx, Bar::Title(Side::Center));
        let right = items::elements(window, cx, Bar::Title(Side::Right));
        let config = side_bars::config(cx);
        let segments = side_bars::segments(config.title, cx, window);
        let has_pages = pages::top(cx, window.window_handle().window_id()).is_some();
        if has_pages && segments[0] == Pixels::ZERO {
            left.append(&mut center);
        }
        tracing::trace!(
            left = left.len(),
            center = center.len(),
            right = right.len(),
            title = !has_pages,
            "rendering title bar",
        );
        let mut bar = yard_ui::TitleBar::new(SharedString::from(self.node.to_string()))
            .window_groups(segments);
        if let Some(provider) = cx.try_global::<TitleMenuProvider>() {
            bar = (provider.attach)(bar, window, cx);
        }
        for item in left {
            bar = bar.left(item);
        }
        if let Some(toggle) = side_bars::toggle_control(window, cx, SideBar::Left) {
            bar = bar.left(toggle);
        }
        for icon in side_bars::icons(window, cx, SideBar::Left, ViewIcons::TitleBar) {
            bar = bar.left(yard_ui::production_a11y_element(icon, |_, _, _, _| {
                Vec::new()
            }));
        }
        if !has_pages {
            bar = bar.center(
                div().debug_selector(|| "window-title".into()).child(
                    yard_ui::Label::caption(effective_window_title(window, cx).unwrap_or_default())
                        .id("window-title"),
                ),
            );
            for item in center.drain(..) {
                bar = bar.center(item);
            }
        } else {
            let tabs = pages::page_tabs(window, cx);
            let tab_min_width = pages::page_tabs_min_width(window, cx);
            bar = bar.zone_min_width(tab_min_width);
            bar = if center.is_empty() {
                bar.zone(tabs)
            } else {
                // Keep the joined group's cut aligned with its side bar. Center
                // contributions precede the scrolling tabs outside that fixed cut.
                bar.zone(
                    yard_ui::h_flex()
                        .size_full()
                        .min_w_0()
                        .child(
                            yard_ui::h_flex()
                                .min_w_0()
                                .overflow_hidden()
                                .gap_1()
                                .children(center),
                        )
                        .child(div().flex_1().min_w(tab_min_width).h_full().child(tabs)),
                )
            };
        }
        for icon in side_bars::icons(window, cx, SideBar::Right, ViewIcons::TitleBar) {
            bar = bar.right(yard_ui::production_a11y_element(icon, |_, _, _, _| {
                Vec::new()
            }));
        }
        for item in right {
            bar = bar.right(item);
        }
        if let Some(toggle) = side_bars::toggle_control(window, cx, SideBar::Right) {
            bar = bar.right(toggle);
        }
        yard_ui::production_a11y_element(
            div()
                .id("title-area")
                .debug_selector(|| "yard-title-bar".into())
                .relative()
                .w_full()
                .role(Role::Group)
                .aria_label(yard_i18n::t(cx, "yard_shell.window_bars.title_bar"))
                .child(bar),
            |_, _, _, _| Vec::new(),
        )
    }
}

struct StatusBarFrame {
    node: NodeId,
    pending_keys: Option<Vec<gpui::Keystroke>>,
}

impl Render for StatusBarFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        let mut left = items::elements(window, cx, Bar::Status(Side::Left));
        let mut center = items::elements(window, cx, Bar::Status(Side::Center));
        let right = items::elements(window, cx, Bar::Status(Side::Right));
        let claim = pages::claim(cx, window.window_handle().window_id(), false);
        let has_items = !left.is_empty() || !center.is_empty() || !right.is_empty();
        if !has_items && claim.is_none() {
            return div().into_any_element();
        }
        // A page's claim takes the middle: the center items join the left group.
        if claim.is_some() {
            left.append(&mut center);
        }
        tracing::trace!(
            left = left.len(),
            center = center.len(),
            right = right.len(),
            "rendering status bar"
        );
        let mut bar = yard_ui::StatusBar::new(SharedString::from(self.node.to_string()))
            .window_groups(side_bars::segments(
                side_bars::config(cx).status,
                cx,
                window,
            ))
            .aria_label(yard_i18n::t(cx, "yard_shell.window_bars.status_bar"));
        if let Some(zone) = claim {
            bar = bar.zone(pages::zone_element(window, cx, zone, false));
        }
        for item in left {
            bar = bar.left(item);
        }
        for item in center {
            bar = bar.center(item);
        }
        if let Some(keys) = &self.pending_keys {
            let text = yard_ui::text_for_keystrokes(keys, cx);
            bar = bar.right(yard_ui::Label::caption(text));
        }
        for item in right {
            bar = bar.right(item);
        }
        div()
            .id("yard-status-bar")
            .debug_selector(|| "yard-status-bar".into())
            .child(bar)
            .when(
                has_items || items::status_items(cx).next().is_some(),
                |bar| item_menu::attach(bar, cx),
            )
            .into_any_element()
    }
}

struct BodyFrame {
    slots: Slots,
}

impl Render for BodyFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        // A page above the root shows in its place; the root stays alive.
        let window_id = window.window_handle().window_id();
        // The focus moves after the draw that shows the body's change.
        let transition = pages::transition_due(cx, window_id).then(|| {
            canvas(
                |_, _, _| {},
                |_, (), window, cx| {
                    let handle = window.window_handle();
                    cx.defer(move |cx| {
                        // Fails only when the window has gone.
                        handle
                            .update(cx, |_, window, cx| pages::run_transition(window, cx))
                            .ok();
                    });
                },
            )
            .absolute()
            .size_0()
        });
        if let Some((page, _)) = pages::body(window, cx) {
            let container = pages::container(cx, window_id);
            return div()
                .id("yard-page")
                .size_full()
                .grid()
                .grid_cols(1)
                .grid_rows(1)
                // Tracked only to find the page's first control: a press on
                // the page's blank space, of any button, never focuses the wrapper.
                .when_some(container, |div, container| div.track_focus(&container))
                .tab_index(0)
                .tab_group()
                .on_any_mouse_down(|_, window, _| window.prevent_default())
                .child(page)
                .children(transition)
                .into_any_element();
        }
        let zoomed_view = state_of(window_id, cx).and_then(|state_handle| {
            let state = state_handle.borrow();
            let node = state.zoomed.clone()?;
            let view = state.nodes.view(&node)?;
            let layers = state.tree.borrow();
            let tabs = component_of(layers.current(), &node)?.as_str() == "yard.tabs";
            let title = (!tabs).then(|| tab_title(&state, &node, cx).0);
            Some((node, view, title))
        });
        let body = div().size_full().grid().grid_cols(1).grid_rows(1);
        let body = if let Some((node, view, title)) = zoomed_view {
            let card = yard_ui::raised_frame(yard_ui::v_flex(), cx)
                .size_full()
                .bg(yard_ui::palette(cx).background)
                .overflow_hidden()
                .when_some(title, |card, title| {
                    card.child(
                        yard_ui::h_flex()
                            .flex_none()
                            .h(yard_ui::tab_bar_height(cx))
                            .px(yard_ui::Space::S8.rems(cx))
                            .gap(yard_ui::Space::S4.rems(cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(yard_ui::Label::new(title).truncate()),
                            )
                            .child(zoom_out_button(&node, cx)),
                    )
                })
                .child(div().flex_1().min_h_0().child(view));
            body.p(yard_ui::Space::S8.rems(cx)).child(card)
        } else {
            body.children(self.slots.views("children"))
        };
        body.children(transition).into_any_element()
    }
}

fn zoom_out_button(node: &NodeId, cx: &App) -> impl IntoElement + use<> {
    let label = yard_i18n::t(cx, "yard_shell.zoom_out");
    let node = node.clone();
    let exit = move |window: &mut Window, cx: &mut App| {
        let Some(state) = state_of(window.window_handle().window_id(), cx) else {
            return;
        };
        if state.borrow().zoomed.as_ref() == Some(&node) {
            layout_action(LayoutAction::ToggleZoom, Some(&node), window, cx);
            let focus = shown_node_focus(&state.borrow(), cx, node.as_str());
            if let Some(focus) = focus {
                focus.handle.focus(window, cx);
            }
        }
    };
    let shortcut = exit.clone();
    div()
        .flex_none()
        .on_action(move |_: &ToggleZoom, window, cx| shortcut(window, cx))
        .child(
            yard_ui::IconButton::new("zoom-out", yard_ui::IconName::Minimize)
                .aria_label(label.clone())
                .icon_size(yard_ui::IconSize::Small)
                .tooltip(yard_ui::Tooltip::text(label))
                .on_click(exit),
        )
}

/// The node a toggle shows and hides, read from its `node` prop.
#[derive(Clone, Debug, PartialEq)]
struct ToggleNode(NodeId);

impl serde::Serialize for ToggleNode {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for ToggleNode {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = <String as serde::Deserialize>::deserialize(deserializer)?;
        NodeId::parse(&name)
            .map(ToggleNode)
            .map_err(|error| serde::de::Error::custom(format!("invalid node ID {name:?}: {error}")))
    }
}

/// An icon of the UI kit, named in snake case, as `info` or `x_circle`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ToggleIcon(yard_ui::IconName);

impl ToggleIcon {
    fn name(self) -> &'static str {
        self.0
            .path()
            .trim_start_matches("icons/")
            .trim_end_matches(".svg")
    }
}

impl serde::Serialize for ToggleIcon {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> serde::Deserialize<'de> for ToggleIcon {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = <String as serde::Deserialize>::deserialize(deserializer)?;
        yard_ui::IconName::from_name(&name)
            .map(ToggleIcon)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown icon {name:?}")))
    }
}

/// The props of `yard.toggle`.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct ToggleProps {
    node: Option<ToggleNode>,
    icon: Option<ToggleIcon>,
    tooltip: Option<String>,
    alone: bool,
}

/// Why a toggle cannot show or hide its node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToggleProblem {
    Missing,
    Itself,
    Ancestor,
}

/// Whether a toggle's node is hidden, or why the toggle cannot act on it.
fn toggle_target(tree: &Tree, toggle: &NodeId, target: &NodeId) -> Result<bool, ToggleProblem> {
    if toggle == target {
        return Err(ToggleProblem::Itself);
    }
    if node_of(tree, target).is_none() {
        return Err(ToggleProblem::Missing);
    }
    let mut current = toggle.clone();
    while let Some((parent, _, _, _)) = current_location(tree, &current) {
        if &parent == target {
            return Err(ToggleProblem::Ancestor);
        }
        current = parent;
    }
    Ok(tree.is_hidden(target))
}

/// The component `yard.toggle`: a button that shows or hides the node its
/// props name, as Zed's `PanelButtons` show and hide its docks' panels.
struct Toggle {
    node: NodeId,
    props: ToggleProps,
    /// The problem last logged and the node it names, so that a problem is
    /// logged again only when it changes.
    warned: Option<(ToggleProblem, NodeId)>,
}

impl Render for Toggle {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        let (Some(ToggleNode(target)), Some(ToggleIcon(icon))) =
            (self.props.node.clone(), self.props.icon)
        else {
            return div().into_any_element();
        };
        let Some(state_handle) = state_of(window.window_handle().window_id(), cx) else {
            return div().into_any_element();
        };
        let layout_state = state_handle.borrow();
        let state = toggle_target(layout_state.tree.borrow().current(), &self.node, &target);
        let toggled = match state {
            Ok(hidden) => !hidden && !empty_in(cx, &layout_state, &target, Emptiness::Ask),
            Err(problem) => {
                let message = match problem {
                    ToggleProblem::Missing => format!(
                        "toggle {} names node {target}, which is not in the tree; it is disabled",
                        self.node
                    ),
                    ToggleProblem::Itself => {
                        format!("toggle {} names itself; it is disabled", self.node)
                    }
                    ToggleProblem::Ancestor => format!(
                        "toggle {} names node {target}, which is above it; it is disabled",
                        self.node
                    ),
                };
                let warned = Some((problem, target.clone()));
                if self.warned != warned {
                    self.warned = warned;
                    log::warn!("{message}");
                }
                tracing::trace!("{message}");
                false
            }
        };
        let tooltip = self
            .props
            .tooltip
            .clone()
            .map(SharedString::from)
            .unwrap_or_else(|| tab_title(&layout_state, &target, cx).0);
        tracing::trace!(
            toggle = %self.node,
            node = %target,
            toggled,
            disabled = state.is_err(),
            "rendering toggle"
        );
        let toggle = self.node.clone();
        yard_ui::IconButton::new(SharedString::from(format!("toggle:{}", self.node)), icon)
            .aria_label(tooltip.clone())
            .icon_size(yard_ui::IconSize::Small)
            .toggle_state(toggled)
            .disabled(state.is_err())
            .tooltip(yard_ui::Tooltip::text(tooltip))
            .on_click(move |window, cx| {
                let _window = window_scope(window, cx);
                if let Some(state) = state_of(window.window_handle().window_id(), cx) {
                    click_toggle(&state, cx, &toggle);
                }
            })
            .into_any_element()
    }
}

/// Shows a toggle's node when it is hidden, first hiding the other shown
/// nodes of its slot with `alone`, and hides it when it is shown.
fn click_toggle(state_handle: &Rc<RefCell<WindowState>>, cx: &mut App, toggle: &NodeId) {
    let Some((target, alone, hidden, others)) = (|| {
        let layout_state = state_handle.borrow();
        let props = layout_state
            .nodes
            .view(toggle)?
            .downcast::<NodeView>()
            .ok()?
            .read(cx)
            .view
            .clone()
            .downcast::<Toggle>()
            .ok()?
            .read(cx)
            .props
            .clone();
        let target = props.node?.0;
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let hidden = toggle_target(tree, toggle, &target).ok()?;
        let others: Vec<NodeId> = if props.alone && hidden {
            current_location(tree, &target)
                .and_then(|(parent, slot, _, _)| {
                    tree.slots(&parent)
                        .find(|(name, _)| **name == slot)
                        .map(|(_, children)| {
                            children
                                .iter()
                                .filter(|child| child.id != target && !tree.is_hidden(&child.id))
                                .map(|child| child.id.clone())
                                .collect()
                        })
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        Some((target, props.alone, hidden, others))
    })() else {
        return;
    };
    let _group = tracing::info_span!(
        "toggle",
        toggle = toggle.as_str(),
        node = target.as_str(),
        shown = hidden,
    )
    .entered();
    tracing::debug!(alone, others = others.len(), "toggle clicked");
    for other in others {
        set_hidden("yard", state_handle, None, cx, other.as_str(), true);
    }
    set_hidden("yard", state_handle, None, cx, target.as_str(), !hidden);
}

struct NodeFocus {
    handle: FocusHandle,
    taken: Cell<bool>,
    clipped: Cell<bool>,
}

pub(super) struct NodeView {
    node: NodeId,
    focus: Option<Rc<NodeFocus>>,
    pub(super) view: AnyView,
    // A refused zone still receives the release so the refusal is logged once.
    zone: Option<(DropZone, bool)>,
}

impl NodeView {
    fn set_drop_zone(
        &mut self,
        state: &WindowState,
        zone: Option<(DropZone, bool)>,
        cx: &mut Context<Self>,
    ) {
        if self.zone != zone {
            self.zone = zone;
            let target = drop_target_name(state, &self.node);
            tracing::trace!(target = %target, zone = zone.map_or("none", |(zone, _)| zone.name()), "drop zone");
            cx.notify();
        }
    }
}

impl Render for NodeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let (in_bar, in_title, content_tab_group) = state_of(
            window.window_handle().window_id(),
            cx,
        )
        .map_or((false, false, false), |state| {
            let state = state.borrow();
            let layers = state.tree.borrow();
            let tree = layers.current();
            let parent = current_location(tree, &self.node).map(|(parent, _, _, _)| parent);
            let in_bar = parent
                .as_ref()
                .is_some_and(|parent| matches!(parent.as_str(), "title_bar" | "status_bar"));
            let in_title = parent
                .as_ref()
                .is_some_and(|parent| parent.as_str() == "title_bar");
            let is_container = component_of(tree, &self.node).is_some_and(|component| {
                matches!(component.as_str(), "yard.row" | "yard.column" | "yard.tabs")
            });
            // Split and tab layouts assign ordered regions to their own children.
            (in_bar, in_title, !in_bar && !is_container)
        });
        let container = if matches!(self.node.as_str(), "title_bar" | "status_bar") {
            div().relative().w_full().flex_none()
        } else if in_bar {
            // On Windows, interactive contributions mask the native caption hitbox.
            yard_ui::h_flex()
                .relative()
                .h_full()
                .flex_shrink_0()
                .when(in_title && cfg!(target_os = "windows"), |item| {
                    item.occlude()
                })
                .when(in_title, |item| {
                    let focus = self.focus.as_ref().map(|focus| focus.handle.clone());
                    item.on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        if !window.default_prevented()
                            && let Some(focus) = &focus
                        {
                            focus.focus(window, cx);
                            window.prevent_default();
                        }
                        cx.stop_propagation();
                    })
                })
        } else {
            div()
                .relative()
                .size_full()
                .grid()
                .grid_cols(1)
                .grid_rows(1)
        }
        .id(SharedString::from(format!("drop:{}", self.node)));
        let container = if self.focus.is_some() && !is_frame_node(&self.node) {
            node_layout_actions(
                container.when(content_tab_group, |container| container.tab_group()),
                cx,
            )
        } else {
            container
        };
        if !cx.has_active_drag() {
            self.zone = None;
        }
        let mut container = container.on_drag_move::<DraggedNode>(cx.listener(
            |view, event: &gpui::DragMoveEvent<DraggedNode>, window, cx| {
                // Frame nodes are never children of a split or tab group.
                if is_frame_node(&view.node) {
                    return;
                }
                let Some(state) = state_of(window.window_handle().window_id(), cx) else {
                    return;
                };
                let state = state.borrow();
                let position = event.event.position;
                let Some(zone) = zone_at(event.bounds, position) else {
                    view.set_drop_zone(&state, None, cx);
                    return;
                };
                let next = drop_target_at(&state, cx, position, &event.drag(cx).node)
                    .filter(|(target, _)| target == &view.node)
                    .map(|(_, accepted)| (zone, accepted));
                view.set_drop_zone(&state, next, cx);
            },
        ));
        if let Some((zone, _)) = self.zone {
            container = container.on_drop::<DraggedNode>(cx.listener(
                move |view, dragged: &DraggedNode, window, cx| {
                    view.zone = None;
                    cx.notify();
                    drop_on_zone(cx, window, &dragged.node, &view.node, zone);
                },
            ));
        }
        let container = container
            .child(self.view.clone())
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let Some(state) = state_of(window.window_handle().window_id(), cx) else {
                            return;
                        };
                        if let Some(runtime) =
                            state.borrow().nodes.records.borrow_mut().get_mut(&node)
                        {
                            runtime.bounds = Some(bounds);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .children(
                self.zone
                    .filter(|(_, accepted)| *accepted)
                    .map(|(zone, _)| zone_overlay(zone, yard_ui::palette(cx).drop_target)),
            );
        NodeElement {
            container: Some(container),
            focus: self.focus.clone(),
            in_bar,
        }
        .into_any_element()
    }
}

// A component can take its handle during its first render, while this div is
// laying out its children. Decide which element tracks focus before prepaint.
struct NodeElement {
    container: Option<Stateful<Div>>,
    focus: Option<Rc<NodeFocus>>,
    in_bar: bool,
}

impl Element for NodeElement {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = <Stateful<Div> as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.container.as_ref().unwrap().id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.container.as_ref().unwrap().source_location()
    }

    fn a11y_role(&self) -> Option<Role> {
        self.container.as_ref().unwrap().a11y_role()
    }

    fn a11y_synthetic_children(
        &mut self,
        _: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        builder.parent_node().add_action(AccessibleAction::Focus);
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut container = self.container.take().unwrap();
        let layout = container.request_layout(id, inspector_id, window, cx);
        if let Some(focus) = &self.focus {
            if focus.taken.get() {
                // Clicking the wrapper's padding still focuses the component.
                // Let child elements consume the mouse-down first.
                let handle = focus.handle.clone();
                container
                    .interactivity()
                    .on_any_mouse_down(move |_, window, cx| {
                        if !window.default_prevented() {
                            handle.focus(window, cx);
                            window.prevent_default();
                        }
                    });
            } else {
                container = container.role(Role::Group).track_focus(&focus.handle);
            }
        }
        self.container = Some(container);
        layout
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if let Some(focus) = &self.focus {
            focus
                .clipped
                .set(self.in_bar && side_bars::fully_clipped(bounds, window));
        }
        self.container
            .as_mut()
            .unwrap()
            .prepaint(id, inspector_id, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.container.as_mut().unwrap().paint(
            id,
            inspector_id,
            bounds,
            layout,
            prepaint,
            window,
            cx,
        );
    }
}

#[derive(Clone)]
struct DraggedNode {
    node: NodeId,
    label: SharedString,
    icon: Option<yard_ui::IconName>,
}

impl Render for DraggedNode {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = yard_ui::palette(cx);
        div()
            .px_3()
            .py_1()
            .bg(palette.background)
            .border_1()
            .border_color(palette.border)
            .text_color(palette.text)
            .font(yard_ui::ui_font(cx))
            .child(
                yard_ui::h_flex()
                    .gap_1()
                    .children(self.icon.map(|icon| {
                        yard_ui::Icon::new(icon)
                            .size(yard_ui::IconSize::Small)
                            .color(yard_ui::TextColor::Muted)
                    }))
                    .child(yard_ui::Label::new(self.label.clone())),
            )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Before,
    After,
}

#[derive(Clone)]
struct Component {
    slots: Vec<SlotName>,
    create: Factory,
}

/// A node's shown children, read from the tree and view map at call time.
#[derive(Clone)]
pub struct Slots {
    node: NodeId,
    tree: Weak<RefCell<Layers>>,
    nodes: Weak<NodeMap>,
    items: Weak<RefCell<ItemChildren>>,
}

struct LiveSlots {
    tree: Rc<RefCell<Layers>>,
    nodes: Rc<NodeMap>,
    items: Rc<RefCell<ItemChildren>>,
}

impl Slots {
    fn live(&self) -> Option<LiveSlots> {
        Some(LiveSlots {
            tree: self.tree.upgrade()?,
            nodes: self.nodes.upgrade()?,
            items: self.items.upgrade()?,
        })
    }

    pub fn nodes(&self, slot: &str) -> Vec<NodeId> {
        let Some(live) = self.live() else {
            return Vec::new();
        };
        let layers = live.tree.borrow();
        let tree = layers.current();
        slot_nodes(tree, &live.items.borrow(), &self.node, slot)
            .into_iter()
            .filter(|node| !hidden(tree, node) && live.nodes.has_view(node))
            .collect()
    }

    pub fn views(&self, slot: &str) -> Vec<AnyView> {
        let Some(live) = self.live() else {
            return Vec::new();
        };
        let layers = live.tree.borrow();
        let tree = layers.current();
        slot_nodes(tree, &live.items.borrow(), &self.node, slot)
            .into_iter()
            .filter(|node| !hidden(tree, node))
            .filter_map(|node| live.nodes.view(&node))
            .collect()
    }
}

fn template_id(node: &NodeId) -> NodeId {
    node.as_str().split_once('@').map_or_else(
        || node.clone(),
        |(template, _)| NodeId::parse(template).expect("copy template ID"),
    )
}

fn hidden(tree: &Tree, node: &NodeId) -> bool {
    tree.is_hidden(&template_id(node))
}

fn slot_nodes(tree: &Tree, items: &ItemChildren, parent: &NodeId, slot: &str) -> Vec<NodeId> {
    if let Some(copies) = items.get(&(parent.clone(), slot.into())) {
        return copies.clone();
    }
    // A copy is the template alone; descendants are not copied, so a container copy shows its slots empty.
    tree.slots(parent)
        .find(|(name, _)| name.as_str() == slot)
        .map(|(_, children)| children.iter().map(|child| child.id.clone()).collect())
        .unwrap_or_default()
}

type WindowOwner = Rc<Cell<Option<gpui::WindowId>>>;

/// What the app does when the last window closes, unless an extension
/// needs it to stay alive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LastWindowPolicy {
    /// Stay alive on macOS and quit on other systems.
    #[default]
    PlatformDefault,
    /// Quit on every system.
    Quit,
    /// Stay alive on every system.
    KeepAlive,
}

pub(super) struct WindowRecord {
    state: Weak<RefCell<WindowState>>,
    items: WeakEntity<items::ItemWindow>,
    bars: WeakEntity<side_bars::WindowBars>,
    pages: WeakEntity<pages::WindowPages>,
    menu_bar: WeakEntity<WindowMenuBar>,
}

pub(super) fn window_menu_bar(window: &Window, cx: &App) -> Option<Entity<WindowMenuBar>> {
    cx.try_global::<Registry>()?
        .windows
        .get(&window.window_handle().window_id())?
        .menu_bar
        .upgrade()
}

fn observe_window_parts<T: 'static>(window: &Window, cx: &mut Context<T>) {
    let window_id = window.window_handle().window_id();
    let Some(record) = cx
        .try_global::<Registry>()
        .and_then(|registry| registry.windows.get(&window_id))
    else {
        return;
    };
    let (items, bars, pages) = (
        record.items.upgrade(),
        record.bars.upgrade(),
        record.pages.upgrade(),
    );
    if let Some(items) = items {
        cx.observe(&items, |_, _, cx| cx.notify()).detach();
    }
    if let Some(bars) = bars {
        cx.observe(&bars, |_, _, cx| cx.notify()).detach();
    }
    if let Some(pages) = pages {
        cx.observe(&pages, |_, _, cx| cx.notify()).detach();
    }
}

pub(super) struct Registry {
    catalogs_registered: bool,
    extensions: BTreeMap<String, usize>,
    http_client_slot: OnceCell<yard_http::HttpClient>,
    extensions_off: bool,
    urls: UrlRouting,
    files: FileRouting,
    components: BTreeMap<ComponentId, Component>,
    action_handlers: Vec<ActionHandler>,
    pub(super) states: BTreeMap<ComponentId, StateRegistration>,
    titles: BTreeMap<ComponentId, TitleReader>,
    tab_guards: BTreeMap<ComponentId, tab_close::Guard>,
    required: BTreeSet<ComponentId>,
    slots_for_one: Vec<(ComponentId, SlotName)>,
    item_slots: BTreeMap<(NodeId, String), ItemDeclaration>,
    item_tabs: BTreeMap<NodeId, ItemTabsHooks>,
    providers: BTreeMap<ComponentId, Vec<Provider>>,
    window_contexts: BTreeMap<TypeId, AnyEntity>,
    requirements: BTreeMap<ComponentId, Vec<(TypeId, &'static str)>>,
    empties: BTreeMap<ComponentId, EmptyReader>,
    window_title: Option<SharedString>,
    // While an update is pending, remember the title each new shell started with.
    window_title_pending: Option<BTreeMap<gpui::WindowId, SharedString>>,
    layout_file: Option<PathBuf>,
    named_layout_files: Option<NamedLayoutFiles>,
    named_layouts: BTreeMap<String, NamedLayout>,
    size_hints: BTreeMap<ComponentId, SizeHints>,
    default: Rc<RefCell<WindowState>>,
    windows: BTreeMap<gpui::WindowId, WindowRecord>,
    owner: WindowOwner,
    logged_window: WindowOwner,
    active_history: RefCell<Vec<gpui::WindowId>>,
    ever_opened: bool,
    last_window_policy: LastWindowPolicy,
    keep_alive: BTreeSet<String>,
    reopen_handler: Option<WindowOpener>,
    window_opener: Option<WindowOpener>,
    warned_window_opener: bool,
}

pub(super) struct WindowState {
    own_title: Option<SharedString>,
    placement: Rc<WindowPlacement>,
    fullscreen_transition: Option<FullscreenTransition>,
    pub(super) pending_states: WindowStates,
    main: bool,
    named_nodes: BTreeSet<NodeId>,
    item_states: BTreeMap<(NodeId, String), ItemState>,
    item_children: Rc<RefCell<ItemChildren>>,
    item_window: Option<ItemWindow>,
    item_group: Option<ItemGroup>,
    item_group_serial: u64,
    item_new_pending: BTreeSet<NodeId>,
    pub(super) tree: Rc<RefCell<Layers>>,
    nodes: Rc<NodeMap>,
    root_focus_handle: Option<FocusHandle>,
    shell: Option<WeakEntity<Shell>>,
    splits: Vec<WeakEntity<Split>>,
    tabs: Vec<WeakEntity<TabsView>>,
    tab_drag: Option<WeakEntity<DraggedNode>>,
    closing_tabs: BTreeMap<gpui::EntityId, Rc<()>>,
    closed_tabs: VecDeque<tab_close::ClosedTab>,
    extension_root: Option<NodeId>,
    pub(super) zoomed: Option<NodeId>,
    shown_layout: SharedString,
    unavailable_layout: Option<String>,
    // Each skipped operation follows this many applied operations.
    kept_operations: Vec<(usize, Operation)>,
    saved_layers: BTreeMap<String, Vec<Operation>>,
    /// The session file of a window opened from the session, and the named
    /// layouts whose user layers the session gave it: a switch to one of
    /// them uses that layer, not the layout's file.
    session_layers: Option<(PathBuf, BTreeSet<String>)>,
    startup_tree: Tree,
    warned_named_files: bool,
    views_created: bool,
    default_fixed: bool,
    layout_observers: LayoutObservers,
    next_layout_observer: u64,
    /// The zoom saved at the last run, given once the window's views exist:
    /// `Some(None)` is a saved `null`.
    pub(super) given_zoom: Option<Option<String>>,
}

impl Default for Registry {
    fn default() -> Self {
        let mut components: BTreeMap<_, _> = [
            ("yard.row", Axis::Horizontal),
            ("yard.column", Axis::Vertical),
        ]
        .into_iter()
        .map(|(name, axis)| {
            (
                ComponentId::parse(name).unwrap(),
                Component {
                    slots: vec![SlotName::parse("children").unwrap()],
                    create: Rc::new(move |node, slots, window, cx| {
                        let (shares, sizes) = read_sizes(&node.id, &node.component, &node.props);
                        let rem_size = yard_ui::ui_font_size(cx);
                        let split = cx.new(|_| Split {
                            node: node.id.clone(),
                            axis,
                            slots,
                            shares,
                            sizes,
                            shown_nodes: Vec::new(),
                            shown_shares: Rc::new(RefCell::new(Vec::new())),
                            shown_given: Vec::new(),
                            rem_size,
                        });

                        let Some(state_handle) = state_of(window.window_handle().window_id(), cx)
                        else {
                            return split.into();
                        };
                        let mut layout_state = state_handle.borrow_mut();
                        layout_state.splits.push(split.downgrade());
                        let weak = split.downgrade();
                        let tell_state = Rc::downgrade(&state_handle);
                        let tell_node = node.id.clone();
                        let tell_component = node.component.clone();
                        let teller: Teller = Rc::new(move |props, cx| {
                            let (Some(split), Some(state)) = (weak.upgrade(), tell_state.upgrade())
                            else {
                                return;
                            };
                            let (shares, sizes) = read_sizes(&tell_node, &tell_component, props);
                            split.update(cx, |split, cx| {
                                split.set_sizes(&state.borrow(), shares, sizes, cx);
                                cx.notify();
                            });
                            tracing::debug!(node = %tell_node, "view told");
                        });
                        layout_state.nodes.entry(&node.id).teller = Some(teller);
                        split.into()
                    }),
                },
            )
        })
        .collect();
        components.insert(
            ComponentId::parse("yard.tabs").unwrap(),
            Component {
                slots: vec![SlotName::parse("children").unwrap()],
                create: Rc::new(|node, slots, window, cx| {
                    let window_id = window.window_handle().window_id();
                    let focus = slots
                        .nodes
                        .upgrade()
                        .and_then(|nodes| nodes.focus(&node.id))
                        .expect("tabs node focus");
                    let tabs = cx.new(|cx| {
                        if let Some(items) = items::item_window(cx, window_id) {
                            cx.observe(&items, |_, _, cx| cx.notify()).detach();
                        }
                        TabsView {
                            node: node.id.clone(),
                            focus: focus.handle.clone(),
                            new_button: cx.focus_handle(),
                            drawn: None,
                            passed: false,
                            // The wrapper precedes even the lowest child index in its group.
                            content: cx.focus_handle().tab_index(isize::MIN).tab_stop(false),
                            slots,
                            selected: None,
                            history: TabHistory::default(),
                            last_shown: Vec::new(),
                            lost: None,
                            bar_bounds: None,
                            scroll: ScrollHandle::new(),
                            scrolled_to: None,
                            seen_offset: Point::default(),
                            pending: None,
                        }
                    });
                    if let Some(state) = state_of(window_id, cx) {
                        state.borrow_mut().tabs.push(tabs.downgrade());
                    }
                    tabs.into()
                }),
            },
        );
        components.insert(
            ComponentId::parse("yard.window").unwrap(),
            Component {
                slots: vec![
                    SlotName::parse("title_bar").unwrap(),
                    SlotName::parse("body").unwrap(),
                    SlotName::parse("status_bar").unwrap(),
                ],
                create: Rc::new(|_, slots, window, cx| {
                    let focus: [FocusHandle; 6] =
                        std::array::from_fn(|_| cx.focus_handle().tab_stop(false));
                    side_bars::prepare_window(window, cx, focus.clone());
                    cx.new(|cx| {
                        observe_window_parts(window, cx);
                        WindowFrame { slots, focus }
                    })
                    .into()
                }),
            },
        );
        components.insert(
            ComponentId::parse("yard.title_bar").unwrap(),
            Component {
                slots: vec![
                    SlotName::parse("left").unwrap(),
                    SlotName::parse("center").unwrap(),
                    SlotName::parse("right").unwrap(),
                ],
                create: Rc::new(|node, _, window, cx| {
                    cx.new(|cx| {
                        observe_window_parts(window, cx);
                        if let Some(menu_bar) = window_menu_bar(window, cx) {
                            cx.observe(&menu_bar, |_, _, cx| cx.notify()).detach();
                        }
                        TitleBarFrame {
                            node: node.id.clone(),
                        }
                    })
                    .into()
                }),
            },
        );
        components.insert(
            ComponentId::parse("yard.body").unwrap(),
            Component {
                slots: vec![SlotName::parse("children").unwrap()],
                create: Rc::new(|_, slots, window, cx| {
                    let window_id = window.window_handle().window_id();
                    cx.new(|cx| {
                        if let Some(pages) = pages::window_pages(cx, window_id) {
                            cx.observe(&pages, |_, _, cx| cx.notify()).detach();
                        }
                        BodyFrame { slots }
                    })
                    .into()
                }),
            },
        );
        components.insert(
            ComponentId::parse("yard.status_bar").unwrap(),
            Component {
                slots: vec![
                    SlotName::parse("left").unwrap(),
                    SlotName::parse("center").unwrap(),
                    SlotName::parse("right").unwrap(),
                ],
                create: Rc::new(|node, _, window, cx| {
                    cx.new(|cx| {
                        observe_window_parts(window, cx);
                        let pending_keys = window.pending_input_keystrokes().map(<[_]>::to_vec);
                        cx.observe_pending_input(
                            window,
                            |frame: &mut StatusBarFrame, window, cx| {
                                // GPUI calls this observer after every key, also when nothing is pending.
                                let next = window.pending_input_keystrokes();
                                if frame.pending_keys.as_deref() != next {
                                    frame.pending_keys = next.map(<[_]>::to_vec);
                                    cx.notify();
                                }
                            },
                        )
                        .detach();
                        StatusBarFrame {
                            node: node.id.clone(),
                            pending_keys,
                        }
                    })
                    .into()
                }),
            },
        );
        components.insert(
            ComponentId::parse("yard.toggle").unwrap(),
            Component {
                slots: Vec::new(),
                create: Rc::new(|node, _, window, cx| {
                    let props = read_props::<ToggleProps>(&node.id, &node.component, &node.props);
                    let toggle = cx.new(|_| Toggle {
                        node: node.id.clone(),
                        props,
                        warned: None,
                    });
                    let weak = toggle.downgrade();
                    let tell_node = node.id.clone();
                    let tell_component = node.component.clone();
                    let teller: Teller = Rc::new(move |props, cx| {
                        let Some(toggle) = weak.upgrade() else {
                            return;
                        };
                        let props = read_props::<ToggleProps>(&tell_node, &tell_component, props);
                        toggle.update(cx, |toggle, cx| {
                            toggle.props = props;
                            cx.notify();
                        });
                        tracing::debug!(node = %tell_node, "view told");
                    });
                    if let Some(state) = state_of(window.window_handle().window_id(), cx) {
                        state.borrow().nodes.entry(&node.id).teller = Some(teller);
                    }
                    toggle.into()
                }),
            },
        );
        let mut tree = Tree::default();
        {
            let _frame = tracing::info_span!("window-frame").entered();
            let window_id = NodeId::parse("window").unwrap();
            {
                let _place =
                    tracing::info_span!("root-place", node = "window", component = "yard.window",)
                        .entered();
                // Fresh empty tree; builtin window frame cannot violate placement rules.
                tree.place_root(Node {
                    id: window_id.clone(),
                    component: ComponentId::parse("yard.window").unwrap(),
                    extension: "yard".into(),
                    props: Props::new(),
                })
                .ok();
            }
            {
                let _place = tracing::info_span!(
                    "node-place",
                    node = "title_bar",
                    component = "yard.title_bar",
                    parent = "window",
                    slot = "title_bar",
                )
                .entered();
                // Fresh builtin frame; cannot violate placement rules.
                tree.place(
                    Node {
                        id: NodeId::parse("title_bar").unwrap(),
                        component: ComponentId::parse("yard.title_bar").unwrap(),
                        extension: "yard".into(),
                        props: Props::new(),
                    },
                    &window_id,
                    SlotName::parse("title_bar").unwrap(),
                )
                .ok();
            }
            {
                let _place = tracing::info_span!(
                    "node-place",
                    node = "body",
                    component = "yard.body",
                    parent = "window",
                    slot = "body",
                )
                .entered();
                // Fresh builtin frame; cannot violate placement rules.
                tree.place(
                    Node {
                        id: NodeId::parse("body").unwrap(),
                        component: ComponentId::parse("yard.body").unwrap(),
                        extension: "yard".into(),
                        props: Props::new(),
                    },
                    &window_id,
                    SlotName::parse("body").unwrap(),
                )
                .ok();
            }
            {
                let _place = tracing::info_span!(
                    "node-place",
                    node = "status_bar",
                    component = "yard.status_bar",
                    parent = "window",
                    slot = "status_bar"
                )
                .entered();
                // Fresh builtin frame; cannot violate placement rules.
                tree.place(
                    Node {
                        id: NodeId::parse("status_bar").unwrap(),
                        component: ComponentId::parse("yard.status_bar").unwrap(),
                        extension: "yard".into(),
                        props: Props::new(),
                    },
                    &window_id,
                    SlotName::parse("status_bar").unwrap(),
                )
                .ok();
            }
        }
        Self {
            catalogs_registered: false,
            extensions: BTreeMap::new(),
            http_client_slot: OnceCell::new(),
            extensions_off: false,
            urls: UrlRouting::default(),
            files: FileRouting::default(),
            components,
            action_handlers: Vec::new(),
            states: BTreeMap::new(),
            titles: BTreeMap::new(),
            tab_guards: BTreeMap::new(),
            required: BTreeSet::new(),
            slots_for_one: Vec::new(),
            item_slots: BTreeMap::new(),
            item_tabs: BTreeMap::new(),
            providers: BTreeMap::new(),
            window_contexts: BTreeMap::new(),
            requirements: BTreeMap::new(),
            empties: BTreeMap::new(),
            window_title: None,
            window_title_pending: None,
            layout_file: None,
            named_layout_files: None,
            named_layouts: BTreeMap::new(),
            size_hints: BTreeMap::new(),
            default: Rc::new(RefCell::new(WindowState::new(tree))),
            windows: BTreeMap::new(),
            owner: Rc::new(Cell::new(None)),
            logged_window: Rc::new(Cell::new(None)),
            active_history: RefCell::new(Vec::new()),
            ever_opened: false,
            last_window_policy: LastWindowPolicy::default(),
            keep_alive: BTreeSet::new(),
            reopen_handler: None,
            window_opener: None,
            warned_window_opener: false,
        }
    }
}
impl Global for Registry {}

impl WindowState {
    /// The window this state belongs to. The default layout has none.
    fn window_id(&self) -> Option<gpui::WindowId> {
        self.item_window
            .as_ref()
            .map(|(window, _)| window.window_id())
    }

    pub(super) fn node_views(&self) -> Vec<(NodeId, AnyView)> {
        self.nodes
            .records
            .borrow()
            .iter()
            .filter_map(|(id, node)| Some((id.clone(), node.view.clone()?)))
            .collect()
    }

    pub(super) fn first_state_error(&self, id: &NodeId) -> bool {
        !std::mem::replace(&mut self.nodes.entry(id).state_error, true)
    }

    fn saved_user_layer(&self) -> Vec<Operation> {
        let layers = self.tree.borrow();
        let applied = layers.user_layer();
        let mut operations = Vec::with_capacity(applied.len() + self.kept_operations.len());
        let mut start = 0;
        for (end, operation) in &self.kept_operations {
            operations.extend_from_slice(&applied[start..*end]);
            operations.push(operation.clone());
            start = *end;
        }
        operations.extend_from_slice(&applied[start..]);
        operations
    }

    fn new(tree: Tree) -> Self {
        Self {
            own_title: None,
            placement: Rc::default(),
            fullscreen_transition: None,
            pending_states: WindowStates::new(),
            main: false,
            named_nodes: BTreeSet::new(),
            item_states: BTreeMap::new(),
            item_children: Rc::default(),
            item_window: None,
            item_group: None,
            item_group_serial: 0,
            item_new_pending: BTreeSet::new(),
            tree: Rc::new(RefCell::new(Layers::new(tree))),
            nodes: Rc::default(),
            root_focus_handle: None,
            shell: None,
            splits: Vec::new(),
            tabs: Vec::new(),
            tab_drag: None,
            closing_tabs: BTreeMap::new(),
            closed_tabs: VecDeque::new(),
            extension_root: None,
            zoomed: None,
            shown_layout: "yard.default".into(),
            unavailable_layout: None,
            kept_operations: Vec::new(),
            saved_layers: BTreeMap::new(),
            session_layers: None,
            startup_tree: Tree::default(),
            warned_named_files: false,
            views_created: false,
            default_fixed: false,
            layout_observers: Rc::default(),
            next_layout_observer: 0,
            given_zoom: None,
        }
    }
}

// The extension registry exists before an extension can ask for a client.
pub(crate) fn http_client_slot(cx: &App) -> Option<&OnceCell<yard_http::HttpClient>> {
    cx.try_global::<Registry>()
        .map(|registry| &registry.http_client_slot)
}

pub(super) struct WindowScope {
    owner: WindowOwner,
    previous: Option<gpui::WindowId>,
    _span: Option<tracing::span::EnteredSpan>,
    logged: Option<(WindowOwner, Option<gpui::WindowId>)>,
}
impl Drop for WindowScope {
    fn drop(&mut self) {
        self.owner.set(self.previous);
        if let Some((logged, previous)) = &self.logged {
            logged.set(*previous);
        }
    }
}
fn owner_scope(id: gpui::WindowId, cx: &App) -> WindowScope {
    let mut scope = quiet_owner_scope(id, cx);
    if let Some(registry) = cx.try_global::<Registry>() {
        let logged = registry.logged_window.clone();
        let previous = logged.replace(Some(id));
        if previous != Some(id) {
            scope._span = Some(tracing::info_span!("window", id = id.as_u64()).entered());
            scope.logged = Some((logged, previous));
        }
    }
    scope
}
pub(super) fn quiet_owner_scope(id: gpui::WindowId, cx: &App) -> WindowScope {
    let owner = cx
        .try_global::<Registry>()
        .map(|registry| registry.owner.clone())
        .unwrap_or_default();
    let previous = owner.replace(Some(id));
    WindowScope {
        owner,
        previous,
        _span: None,
        logged: None,
    }
}
fn window_scope(window: &Window, cx: &App) -> WindowScope {
    owner_scope(window.window_handle().window_id(), cx)
}
fn window_context(window: &Window, cx: &App) -> WindowScope {
    quiet_owner_scope(window.window_handle().window_id(), cx)
}
fn remember_active(registry: &Registry, id: gpui::WindowId) {
    let mut history = registry.active_history.borrow_mut();
    if history.last() != Some(&id) {
        history.retain(|known| *known != id);
        history.push(id);
    }
}
fn selected_window(cx: &App) -> Option<gpui::WindowId> {
    let registry = cx.try_global::<Registry>()?;
    if let Some(id) = registry.owner.get() {
        return registry.windows.contains_key(&id).then_some(id);
    }
    if let Some(id) = cx.active_window().map(|window| window.window_id())
        && registry.windows.contains_key(&id)
    {
        remember_active(registry, id);
        return Some(id);
    }
    registry
        .active_history
        .borrow()
        .iter()
        .rev()
        .find(|id| registry.windows.contains_key(id))
        .copied()
}
/// The state of the window `id`. `None` when the window is gone, or has no
/// shell: the caller then does nothing.
pub(super) fn state_of(id: gpui::WindowId, cx: &App) -> Option<Rc<RefCell<WindowState>>> {
    cx.try_global::<Registry>()?
        .windows
        .get(&id)?
        .state
        .upgrade()
}
/// The state of `window`, or `None` after logging `no window` at INFO when it
/// has no shell or its shell is gone.
pub(super) fn query_state(window: &Window, cx: &App) -> Option<Rc<RefCell<WindowState>>> {
    let state = state_of(window.window_handle().window_id(), cx);
    if state.is_none() {
        tracing::info!("no window");
    }
    state
}
pub(super) fn try_window_state(cx: &App) -> Option<Rc<RefCell<WindowState>>> {
    let registry = cx.try_global::<Registry>()?;
    Some(
        selected_window(cx)
            .and_then(|id| registry.windows.get(&id)?.state.upgrade())
            .unwrap_or_else(|| registry.default.clone()),
    )
}
pub(super) fn window_state(cx: &App) -> Rc<RefCell<WindowState>> {
    try_window_state(cx).expect("the shell registry is initialized before accessing window state")
}
fn no_window(cx: &App) -> bool {
    cx.try_global::<Registry>()
        .is_some_and(|registry| registry.ever_opened && selected_window(cx).is_none())
}

// Zed chooses the nearest side, with ties ordered top, right, bottom, left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DropZone {
    Top,
    Right,
    Bottom,
    Left,
    Center,
}

impl DropZone {
    fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Center => "center",
        }
    }
    fn axis(self) -> Option<Axis> {
        match self {
            Self::Left | Self::Right => Some(Axis::Horizontal),
            Self::Top | Self::Bottom => Some(Axis::Vertical),
            Self::Center => None,
        }
    }
    fn edge(self) -> Edge {
        match self {
            Self::Top | Self::Left => Edge::Before,
            _ => Edge::After,
        }
    }
}

fn zone_at(bounds: Bounds<Pixels>, position: Point<Pixels>) -> Option<DropZone> {
    if !bounds.contains(&position) {
        return None;
    }
    let size = bounds.size.width.min(bounds.size.height) * 0.2;
    let sides = [
        (DropZone::Top, position.y - bounds.top()),
        (DropZone::Right, bounds.right() - position.x),
        (DropZone::Bottom, bounds.bottom() - position.y),
        (DropZone::Left, position.x - bounds.left()),
    ];
    let (zone, distance) = sides
        .into_iter()
        .min_by_key(|(_, distance)| *distance)
        .unwrap();
    Some(if distance < size {
        zone
    } else {
        DropZone::Center
    })
}

fn zone_overlay(zone: DropZone, color: gpui::Hsla) -> Div {
    let overlay = div()
        .debug_selector(move || format!("DROP-OVERLAY-{}", zone.name()))
        .absolute()
        .bg(color);
    match zone {
        DropZone::Left => overlay
            .top_0()
            .left_0()
            .bottom_0()
            .w(DefiniteLength::Fraction(0.5)),
        DropZone::Right => overlay
            .top_0()
            .right_0()
            .bottom_0()
            .w(DefiniteLength::Fraction(0.5)),
        DropZone::Top => overlay
            .top_0()
            .left_0()
            .right_0()
            .h(DefiniteLength::Fraction(0.5)),
        DropZone::Bottom => overlay
            .bottom_0()
            .left_0()
            .right_0()
            .h(DefiniteLength::Fraction(0.5)),
        DropZone::Center => overlay.inset_0(),
    }
}

fn drop_target_at(
    layout_state: &WindowState,
    cx: &App,
    position: Point<Pixels>,
    dragged: &NodeId,
) -> Option<(NodeId, bool)> {
    #[cfg(any(debug_assertions, feature = "test-support"))]
    debug::record_drop_target_search();
    let registry = cx.try_global::<Registry>()?;
    // Tab bars retain their own indexed/append drop behavior.
    let drawn_bar = find_in_drawn(registry, layout_state, cx, |node| {
        layout_state
            .tabs
            .iter()
            .filter_map(WeakEntity::upgrade)
            .any(|tabs| {
                let tabs = tabs.read(cx);
                &tabs.node == node
                    && tabs
                        .bar_bounds
                        .is_some_and(|bounds| bounds.contains(&position))
            })
            .then_some(())
    })
    .is_some();
    if drawn_bar {
        return None;
    }
    find_in_drawn(registry, layout_state, cx, |node| {
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let (parent, _, _, _) = current_location(tree, node)?;
        let component = component_of(tree, &parent)?.as_str();
        if !matches!(component, "yard.tabs" | "yard.row" | "yard.column") {
            return None;
        }
        let zone = zone_at(layout_state.nodes.bounds(node)?, position)?;
        let accepted = accepts_zone(layout_state, cx, tree, dragged, &parent, component, zone);
        // Stop at a split child's centre without intercepting the shell's drop.
        Some((accepted || component == "yard.tabs").then(|| (node.clone(), accepted)))
    })
    .flatten()
}

// Only decide whether the zone takes this drag. Layout rules run on release.
fn accepts_zone(
    layout_state: &WindowState,
    cx: &App,
    tree: &Tree,
    node: &NodeId,
    parent: &NodeId,
    component: &str,
    zone: DropZone,
) -> bool {
    if component != "yard.tabs" {
        return zone != DropZone::Center;
    }
    if node == parent {
        return false;
    }
    if current_location(tree, node).is_none_or(|(source, _, _, _)| &source != parent) {
        return true;
    }
    zone != DropZone::Center
        && layout_state
            .tabs
            .iter()
            .filter_map(WeakEntity::upgrade)
            .any(|tabs| {
                let tabs = tabs.read(cx);
                &tabs.node == parent && tabs.last_shown.iter().any(|other| other != node)
            })
}

fn drop_target_name(layout_state: &WindowState, shown: &NodeId) -> NodeId {
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let tree = layers.current();
    current_location(tree, shown)
        .and_then(|(parent, _, _, _)| {
            (component_of(tree, &parent)?.as_str() == "yard.tabs").then_some(parent)
        })
        .unwrap_or_else(|| shown.clone())
}

fn drop_on_zone(cx: &mut App, window: &mut Window, node: &NodeId, shown: &NodeId, zone: DropZone) {
    let _window_scope = window_scope(window, cx);
    let Some(state_handle) = state_of(window.window_handle().window_id(), cx) else {
        return;
    };
    if is_copy_id(node.as_str()) || live_copy(&state_handle.borrow(), node.as_str()) {
        shell_move(&state_handle, window, cx, node, shown, 0);
        return;
    }
    let (parent, component) = {
        let layout_state = state_handle.borrow();
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let Some((parent, _, _, _)) = current_location(tree, shown) else {
            return;
        };
        let Some(component) = component_of(tree, &parent) else {
            return;
        };
        if !accepts_zone(
            &layout_state,
            cx,
            tree,
            node,
            &parent,
            component.as_str(),
            zone,
        ) {
            if component.as_str() == "yard.tabs" {
                if node == &parent || zone == DropZone::Center {
                    tracing::info!("moving a node onto itself would make a cycle");
                } else {
                    let _group = tracing::info_span!("split-on-drop", node = %node, target = %parent, edge = zone.name()).entered();
                    tracing::info!("no other shown tab would remain");
                }
            }
            return;
        }
        (parent, component.clone())
    };
    if component.as_str() == "yard.tabs" {
        if zone == DropZone::Center {
            drop_on_tab_bar(window, cx, node, &parent);
            let in_target = {
                let layout_state = state_handle.borrow();
                let tree_handle = layout_state.tree.clone();
                let layers = tree_handle.borrow();
                current_location(layers.current(), node)
                    .is_some_and(|(current, _, _, _)| current == parent)
            };
            if in_target {
                let tabs = state_handle.borrow().tabs.clone();
                for tabs in tabs {
                    tabs.update(cx, |tabs, cx| {
                        if tabs.node == parent {
                            tabs.select(node.clone(), window, cx);
                        }
                    })
                    .ok(); // The drop may have released the tabs.
                }
            }
            return;
        }
    } else {
        let axis = if component.as_str() == "yard.row" {
            Axis::Horizontal
        } else {
            Axis::Vertical
        };
        if zone.axis() == Some(axis) {
            let shown_index = state_handle
                .borrow()
                .splits
                .iter()
                .filter_map(WeakEntity::upgrade)
                .find_map(|split| {
                    let split = split.read(cx);
                    (split.node == parent)
                        .then(|| split.shown_nodes.iter().position(|id| id == shown))
                        .flatten()
                });
            if let Some(index) = shown_index {
                drop_on_edge(&state_handle, window, cx, node, &parent, index, zone.edge());
            }
            return;
        }
    }
    split_on_drop(cx, window, node, shown, zone);
}

fn split_on_drop(cx: &mut App, window: &mut Window, node: &NodeId, shown: &NodeId, zone: DropZone) {
    let Some(state_handle) = state_of(window.window_handle().window_id(), cx) else {
        return;
    };
    let target = &drop_target_name(&state_handle.borrow(), shown);
    let span =
        tracing::info_span!("split-on-drop", node = %node, target = %target, edge = zone.name());
    let _group = span.enter();
    let (parent, slot, index, split, tabs) = {
        let layout_state = state_handle.borrow();
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let Some((parent, slot, index, _)) = current_location(tree, target) else {
            return;
        };
        let free = |prefix| {
            (1..)
                .map(|number| NodeId::parse(&format!("{prefix}-{number}")).unwrap())
                .find(|id| {
                    node_of(tree, id).is_none()
                        && !layout_state.kept_operations.iter().any(|(_, operation)| {
                            matches!(operation, Operation::Add { node, .. } if &node.id == id)
                        })
                })
                .unwrap()
        };
        (parent, slot, index, free("split"), free("tabs"))
    };
    let children = SlotName::parse("children").unwrap();
    let operations = vec![
        Operation::Add {
            node: Node {
                id: split.clone(),
                component: ComponentId::parse(if zone.axis() == Some(Axis::Horizontal) {
                    "yard.row"
                } else {
                    "yard.column"
                })
                .unwrap(),
                extension: "yard".into(),
                props: serde_json::json!({"shares": {target.as_str(): 1, tabs.as_str(): 1}})
                    .as_object()
                    .unwrap()
                    .clone(),
            },
            parent,
            slot,
            at: Position::Index(index),
        },
        Operation::Move {
            node: target.clone(),
            parent: split.clone(),
            slot: children.clone(),
            at: Position::Last,
        },
        Operation::Add {
            node: Node {
                id: tabs.clone(),
                component: ComponentId::parse("yard.tabs").unwrap(),
                extension: "yard".into(),
                props: Props::new(),
            },
            parent: split,
            slot: children.clone(),
            at: if zone.edge() == Edge::Before {
                Position::First
            } else {
                Position::Last
            },
        },
        Operation::Move {
            node: node.clone(),
            parent: tabs,
            slot: children,
            at: Position::Last,
        },
    ];
    apply_layout_batch(&state_handle, cx, Some(window), operations, &span);
}

fn refresh_after_drop(window: &mut Window) {
    window.refresh();
}

fn refresh_window(window: Option<&mut Window>, state: &Rc<RefCell<WindowState>>, cx: &mut App) {
    if let Some(window) = window {
        window.refresh();
        return;
    }
    let (handle, shell) = {
        let state = state.borrow();
        (
            state.item_window.as_ref().map(|(handle, _)| *handle),
            state.shell.as_ref().and_then(WeakEntity::upgrade),
        )
    };
    let Some(handle) = handle else {
        return;
    };
    // Re-entrant updates cannot re-enter the window handle; notify its root view directly.
    if handle.update(cx, |_, window, _| window.refresh()).is_err()
        && let Some(shell) = shell
    {
        cx.notify(shell.entity_id());
    }
}

/// The props of a split: its children's shares by node ID.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct SplitProps {
    shares: BTreeMap<String, serde_json::Value>,
    sizes: BTreeMap<String, serde_json::Value>,
}

/// Reads shares and fixed sizes by child ID, keeping entries for absent children.
/// Fixed sizes retain their stored units until the split assigns on-screen sizes.
/// Invalid shares default to 1; invalid fixed sizes leave the child flexible.
fn read_sizes(
    node: &NodeId,
    component: &ComponentId,
    props: &Props,
) -> (BTreeMap<String, f32>, BTreeMap<String, f32>) {
    let props = read_props::<SplitProps>(node, component, props);
    let sizes = props.sizes.into_iter().filter_map(|(child, value)| {
        let size = value.as_f64().map(|size| size as f32).filter(|size| size.is_finite() && *size > 0.);
        match size {
            Some(size) => Some((child, size)),
            None => {
                log::warn!("prop sizes of node {node} cannot be read: the size of {child} is not a positive number; the default is used");
                None
            }
        }
    }).collect();
    let shares = props.shares
        .into_iter()
        .map(|(child, value)| {
            let share = value
                .as_f64()
                .map(|share| share as f32)
                .filter(|share| share.is_finite() && *share > 0.);
            let share = share.unwrap_or_else(|| {
                log::warn!(
                    "prop shares of node {node} cannot be read: the share of {child} is not a positive number; the default is used"
                );
                1.
            });
            (child, share)
        })
        .collect();
    (shares, sizes)
}

fn reset_shares() -> Props {
    Props::from_iter([("shares".into(), serde_json::Value::Null)])
}

/// Records the end of a resize as one set-props on the split, as the shell.
fn record_resize(
    state_handle: &Rc<RefCell<WindowState>>,
    split: &NodeId,
    shown: &[NodeId],
    preferred: &[Option<Pixels>],
    resized: yard_ui::Resized,
    cx: &mut App,
) {
    if shown.iter().any(|node| is_copy_id(node.as_str())) {
        let entity = state_handle
            .borrow()
            .splits
            .iter()
            .filter_map(WeakEntity::upgrade)
            .find(|entity| &entity.read(cx).node == split);
        if let Some(entity) = entity {
            entity.update(cx, |split, cx| {
                match resized {
                    yard_ui::Resized::Reset => {
                        for node in shown {
                            split.shares.remove(node.as_str());
                        }
                    }
                    yard_ui::Resized::Dragged { sizes, .. } => {
                        for (node, size) in shown.iter().zip(sizes) {
                            match size {
                                yard_ui::AxisSize::Flex(share) => {
                                    split.shares.insert(node.to_string(), share);
                                }
                                yard_ui::AxisSize::Fixed(size) => {
                                    split.sizes.insert(node.to_string(), f32::from(size));
                                }
                            }
                        }
                    }
                }
                split.set_sizes(
                    &state_handle.borrow(),
                    split.shares.clone(),
                    split.sizes.clone(),
                    cx,
                );
                cx.notify();
            });
        }
        tracing::debug!(node = %split, "item copy sizes kept for this run");
        return;
    }
    let (snapped_shut, snapped_open) = match &resized {
        yard_ui::Resized::Dragged {
            snapped_shut,
            snapped_open,
            ..
        } => (snapped_shut.clone(), snapped_open.clone()),
        yard_ui::Resized::Reset => (Vec::new(), Vec::new()),
    };
    let props = match resized {
        yard_ui::Resized::Reset => reset_shares(),
        yard_ui::Resized::Dragged { sizes, .. } => {
            let current = {
                let layout_state = state_handle.borrow();
                let tree_handle = layout_state.tree.clone();
                let layers = tree_handle.borrow();
                node_of(layers.current(), split)
                    .map(|node| node.props.clone())
                    .unwrap_or_default()
            };
            let mut patch = Props::new();
            for key in ["shares", "sizes"] {
                let mut entries = current
                    .get(key)
                    .and_then(serde_json::Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let before = entries.clone();
                for (index, ((child, size), preferred)) in
                    shown.iter().zip(&sizes).zip(preferred).enumerate()
                {
                    if snapped_shut.contains(&index)
                        || (hidden_in(&state_handle.borrow(), child.as_str())
                            && !snapped_open.contains(&index))
                    {
                        continue;
                    }
                    let value = match (key, size) {
                        ("shares", yard_ui::AxisSize::Flex(share)) => Some(*share),
                        // A child still at its preferred size keeps no entry,
                        // so that it follows the UI font.
                        ("sizes", yard_ui::AxisSize::Fixed(pixels))
                            if Some(*pixels) != *preferred =>
                        {
                            Some(f32::from(*pixels))
                        }
                        _ => None,
                    };
                    if let Some(value) = value {
                        let value = value.to_string().parse::<f64>().unwrap_or(1.);
                        entries.insert(child.to_string(), serde_json::json!(value));
                    }
                }
                if entries != before {
                    patch.insert(key.into(), serde_json::Value::Object(entries));
                }
            }
            patch
        }
    };
    if !props.is_empty() {
        run_op(
            "yard",
            state_handle,
            None,
            cx,
            "props",
            split.as_str(),
            |_, node| Ok(Operation::SetProps { node, props }),
        );
    }
    for (indices, hidden) in [(&snapped_shut, true), (&snapped_open, false)] {
        for index in indices {
            if let Some(node) = shown.get(*index) {
                set_hidden("yard", state_handle, None, cx, node.as_str(), hidden);
            }
        }
    }
}

/// The minimum of a component without size hints: 5 rems across and 6.25
/// rems down.
const DEFAULT_MINIMUM: Size<Rems> = Size {
    width: Rems(5.),
    height: Rems(6.25),
};

/// The smallest size of a node, in pixels at `rem_size`: for a split or a
/// tabs container with shown children, what those children need; for any
/// other node, its own `min` hint or the default. Only the shell's own
/// components are containers, and an extension cannot give hints to them.
fn node_minimum(
    registry: &Registry,
    layout_state: &WindowState,
    tree: &Tree,
    node: &NodeId,
    rem_size: Pixels,
    cx: &App,
) -> Size<Pixels> {
    let to_pixels = |size: Size<Rems>| size.map(|rems| rems.to_pixels(rem_size));
    let component = component_of(tree, node).map(ComponentId::as_str);
    let leaf = || {
        component_of(tree, node)
            .and_then(|component| registry.size_hints.get(component))
            .map_or(to_pixels(DEFAULT_MINIMUM), |hints| to_pixels(hints.min))
    };
    if !matches!(component, Some("yard.row" | "yard.column" | "yard.tabs")) {
        return leaf();
    }
    // Each shown child's minimum, computed once.
    let children: Vec<Size<Pixels>> =
        slot_nodes(tree, &layout_state.item_children.borrow(), node, "children")
            .iter()
            .filter(|child| {
                !hidden(tree, child)
                    && layout_state.nodes.has_view(child)
                    && !node_emptiness(
                        registry,
                        layout_state,
                        tree,
                        child,
                        Emptiness::Remembered,
                        cx,
                    )
                    .0
            })
            .map(|child| node_minimum(registry, layout_state, tree, child, rem_size, cx))
            .collect();
    if children.is_empty() {
        return to_pixels(DEFAULT_MINIMUM);
    }
    let largest = children
        .iter()
        .fold(Size::default(), |largest: Size<Pixels>, size| {
            largest.max(size)
        });
    match component {
        Some("yard.tabs") => Size {
            width: largest.width,
            height: largest.height + yard_ui::tab_bar_height(cx),
        },
        _ => {
            let axis = if component == Some("yard.row") {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
            let along: Pixels = children.iter().map(|size| size.along(axis)).sum();
            largest.apply_along(axis, |_| along)
        }
    }
}

struct Split {
    node: NodeId,
    shares: BTreeMap<String, f32>,
    sizes: BTreeMap<String, f32>,
    shown_nodes: Vec<NodeId>,
    shown_shares: Rc<RefCell<Vec<yard_ui::AxisChild>>>,
    /// The size each shown child with no entry in the props was given: its
    /// preferred size, or a share of 1.
    shown_given: Vec<Option<yard_ui::AxisSize>>,
    /// The window's rem size at the last layout.
    rem_size: Pixels,
    axis: Axis,
    slots: Slots,
}

impl Split {
    fn prepare(&mut self, layout_state: &WindowState, window: &Window, cx: &App) {
        self.rem_size = window.rem_size();
        self.reconcile(layout_state, cx, Emptiness::Layout);
    }

    fn reconcile(&mut self, layout_state: &WindowState, cx: &App, mode: Emptiness<'_>) {
        // The axis mutates this vector during mouse events. Save it against the
        // previous IDs before replacing it with the current shown children.
        let mut carried = BTreeMap::new();
        for ((node, share), given) in self
            .shown_nodes
            .iter()
            .zip(self.shown_shares.borrow().iter())
            .zip(&self.shown_given)
        {
            match (given, &share.size) {
                (None, yard_ui::AxisSize::Flex(share)) => {
                    self.shares.insert(node.to_string(), *share);
                }
                (None, yard_ui::AxisSize::Fixed(size)) => {
                    self.sizes.insert(node.to_string(), f32::from(*size));
                }
                // A child with no entry keeps no entry: a drag that is
                // changing it carries its size to the next frame, until the
                // drag's end records it in the props.
                (Some(given), size) => {
                    if size != given {
                        carried.insert(node.clone(), *size);
                    }
                }
            }
        }
        // Entries of children that left the split, are hidden, or are empty
        // are kept, so that such a child has its share again when it is shown.
        // An empty child gets no room, no handle, and no collapsed line.
        let Some(tree) = self.slots.tree.upgrade() else {
            return;
        };
        let nodes = {
            let registry = cx.global::<Registry>();
            let layers = tree.borrow();
            let tree = layers.current();
            let nodes: Vec<_> = slot_nodes(
                tree,
                &layout_state.item_children.borrow(),
                &self.node,
                "children",
            )
            .into_iter()
            .filter(|child| {
                layout_state.nodes.has_view(child)
                    && !node_emptiness(registry, layout_state, tree, child, mode, cx).0
            })
            .collect();
            nodes
        };
        let same_children = nodes == self.shown_nodes;
        let (shares, given): (Vec<_>, Vec<_>) = nodes
            .iter()
            .map(|node| {
                let (mut child, given) = self.size_for(layout_state, node, cx);
                if same_children
                    && given.is_some()
                    && let Some(size) = carried.get(node)
                {
                    child.size = *size;
                }
                if same_children {
                    child.collapsed = self.shown_shares.borrow()
                        [self.shown_nodes.iter().position(|id| id == node).unwrap()]
                    .collapsed;
                }
                (child, given)
            })
            .unzip();
        self.shown_given = given;
        if !same_children {
            // The axis cancels a positional drag when the vector changes.
            self.shown_shares = Rc::new(RefCell::new(shares));
        } else {
            *self.shown_shares.borrow_mut() = shares;
        }
        self.shown_nodes = nodes;
    }

    /// Chooses a fixed size before consulting the child's flexible share,
    /// and the child's preferred size where it has neither. Also gives the
    /// size it chose for a child with no entry.
    fn size_for(
        &self,
        layout_state: &WindowState,
        node: &NodeId,
        cx: &App,
    ) -> (yard_ui::AxisChild, Option<yard_ui::AxisSize>) {
        let registry = cx.global::<Registry>();
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();

        let preferred = component_of(tree, node)
            .and_then(|component| registry.size_hints.get(component))
            .and_then(|hints| match self.axis {
                Axis::Horizontal => hints.preferred.width,
                Axis::Vertical => hints.preferred.height,
            })
            .map(|preferred| preferred.to_pixels(self.rem_size));
        let (size, given) = if let Some(&size) = self
            .sizes
            .get(node.as_str())
            .or_else(|| self.sizes.get(template_id(node).as_str()))
        {
            (yard_ui::AxisSize::Fixed(gpui::px(size)), false)
        } else if let Some(share) = self
            .shares
            .get(node.as_str())
            .or_else(|| self.shares.get(template_id(node).as_str()))
        {
            (yard_ui::AxisSize::Flex(*share), false)
        } else if let Some(preferred) = preferred {
            (yard_ui::AxisSize::Fixed(preferred), true)
        } else {
            (yard_ui::AxisSize::Flex(1.), true)
        };
        let min =
            node_minimum(registry, layout_state, tree, node, self.rem_size, cx).along(self.axis);
        (
            yard_ui::AxisChild {
                size,
                min,
                collapsed: hidden(tree, node),
            },
            given.then_some(size),
        )
    }

    fn preferred_sizes(&self) -> Vec<Option<Pixels>> {
        self.shown_given
            .iter()
            .map(|given| match given {
                Some(yard_ui::AxisSize::Fixed(preferred)) => Some(*preferred),
                _ => None,
            })
            .collect()
    }

    fn set_sizes(
        &mut self,
        layout_state: &WindowState,
        shares: BTreeMap<String, f32>,
        sizes: BTreeMap<String, f32>,
        cx: &App,
    ) {
        self.shares = shares;
        self.sizes = sizes;
        let (shown, given) = self
            .shown_nodes
            .iter()
            .map(|node| self.size_for(layout_state, node, cx))
            .unzip();
        *self.shown_shares.borrow_mut() = shown;
        self.shown_given = given;
    }
}

impl Render for Split {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        if let Some(state) = state_of(window.window_handle().window_id(), cx) {
            self.prepare(&state.borrow(), window, cx);
        }
        let nodes = self.slots.nodes.upgrade();
        let children = self
            .shown_nodes
            .iter()
            .cloned()
            .filter_map(|id| nodes.as_ref()?.view(&id).map(|view| (id, view)))
            .enumerate()
            .map(|(index, (child_id, view))| {
                div()
                    .id(SharedString::from(format!("{}:{child_id}", self.node)))
                    .relative()
                    .size_full()
                    .child(tab_region(index as isize, div().size_full()).child(view))
                    .into_any_element()
            })
            .collect();
        let split = self.node.clone();
        let shown = self.shown_nodes.clone();
        let preferred = self.preferred_sizes();
        yard_ui::axis(
            SharedString::from(self.node.to_string()),
            self.axis,
            self.shown_shares.clone(),
            children,
        )
        .can_collapse({
            let nodes = self.shown_nodes.clone();
            let split = self.node.clone();
            let owner = window.window_handle().window_id();
            move |index, cx| {
                let _window_scope = owner_scope(owner, cx);
                let Some(node) = nodes.get(index) else {
                    return false;
                };
                if is_copy_id(node.as_str()) {
                    return false;
                }
                let Some(state_handle) = state_of(owner, cx) else {
                    return false;
                };
                let layout_state = state_handle.borrow();
                let registry = cx.global::<Registry>();
                let allowed = required_rule_error(
                    registry,
                    &layout_state,
                    layout_state.tree.borrow().current(),
                    &Operation::SetHidden {
                        node: node.clone(),
                        hidden: true,
                    },
                )
                .is_none();
                if !allowed {
                    tracing::debug!(split = %split, child = %node, "required child kept");
                }
                allowed
            }
        })
        .on_resized(move |resized, window, cx| {
            let _window_scope = window_scope(window, cx);
            if let Some(state) = state_of(window.window_handle().window_id(), cx) {
                record_resize(&state, &split, &shown, &preferred, resized, cx);
            }
        })
    }
}

#[derive(Debug)]
enum ContentFocus {
    Remembered,
    First,
    None,
}

// GPUI exposes Tab order through focus moves. Finish the search synchronously
// so the next draw sees only the destination, even if Tab wrapped around.
fn focus_content(
    content: &FocusHandle,
    remembered: Option<FocusHandle>,
    fallback: Option<&FocusHandle>,
    accept: impl Fn(&Window) -> bool,
    window: &mut Window,
    cx: &mut App,
) -> ContentFocus {
    if let Some(handle) = remembered.filter(|handle| content.contains(handle, window)) {
        handle.focus(window, cx);
        if accept(window) {
            return ContentFocus::Remembered;
        }
    }
    content.focus(window, cx);
    let mut first = None;
    loop {
        window.focus_next(cx);
        let Some(handle) = window.focused(cx) else {
            break;
        };
        if handle == *content
            || !content.contains(&handle, window)
            || first.as_ref() == Some(&handle)
        {
            break;
        }
        if accept(window) {
            return ContentFocus::First;
        }
        first.get_or_insert(handle);
    }
    if let Some(fallback) = fallback {
        fallback.focus(window, cx);
    } else {
        window.blur(cx);
    }
    ContentFocus::None
}

pub(super) struct TabsView {
    pub(super) node: NodeId,
    slots: Slots,
    pub(super) selected: Option<NodeId>,
    history: TabHistory<NodeId>,
    focus: FocusHandle,
    new_button: FocusHandle,
    content: FocusHandle,
    // Selection can change more than once between draws.
    drawn: Option<NodeId>,
    passed: bool,
    last_shown: Vec<NodeId>,
    /// Keep the original neighbour position until layout confirms the replacement.
    lost: Option<NodeId>,
    bar_bounds: Option<Bounds<Pixels>>,
    /// The tab bar's scroll position: view state, as the selection is.
    scroll: ScrollHandle,
    /// The selected tab the bar was last asked to scroll into view, and its
    /// index among the shown tabs then: a change of either scrolls again.
    scrolled_to: Option<(NodeId, usize)>,
    /// The bar's offset at the end of the last layout or wheel event.
    seen_offset: Point<Pixels>,
    /// The ID of the tab saved at the last run, waiting for the decision:
    /// selected if it has a tab then. An item copy's ID is matched as written.
    pub(super) pending: Option<String>,
}

fn in_tab_bar(window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|key| key.contains("LayoutTabBar"))
}

impl TabsView {
    fn selection_source(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        window
            .focused(cx)
            .filter(|handle| self.content.contains(handle, window) || *handle == self.new_button)
    }

    fn track_focus(&self, window: &Window, cx: &mut Context<Self>) {
        let changed = self.drawn != self.selected;
        let focused = window.focused(cx);
        let in_content = focused
            .as_ref()
            .is_some_and(|handle| self.content.contains(handle, window));
        // GPUI reports focus-out only for active windows. Capture the outgoing
        // control from the last draw, even if the next draw replaces its tab.
        if in_content
            && let Some(id) = &self.drawn
            && self.history.remembered(id) != focused
            && let Some(handle) = &focused
            && !in_tab_bar(window)
        {
            let id = id.clone();
            let handle = handle.downgrade();
            cx.defer_in(window, move |tabs, _, _| tabs.history.remember(&id, handle));
        }
        if !changed && self.focus.is_focused(window) == self.passed {
            return;
        }
        // Layout can discover a replacement only as it draws, for example
        // when the selected tab has become empty.
        let source = if changed && self.drawn.is_some() {
            self.selection_source(window, cx)
        } else {
            None
        };
        let selected = self.selected.clone();
        cx.defer_in(window, move |tabs, window, cx| {
            tabs.drawn = selected;
            tabs.passed = false;
            if tabs.drawn != tabs.selected
                || !tabs.content.is_rendered(window)
                || has_modal(window, cx)
            {
                return;
            }
            if source.is_some_and(|handle| handle.is_focused(window)) {
                tabs.focus.focus(window, cx);
            }
            if tabs.focus.is_focused(window)
                && let Some(id) = &tabs.drawn
            {
                tabs.pass_focus(id, window, cx);
                tabs.passed = tabs.focus.is_focused(window);
            }
        });
    }

    fn pass_focus(&self, id: &NodeId, window: &mut Window, cx: &mut App) {
        let group = tracing::debug_span!(
            "tab-focus", tabs = %self.node, tab = %id, result = tracing::field::Empty
        )
        .entered();
        // A nested tabs container owns focus when its selected card has no control.
        let remembered = self.history.remembered(id).filter(|handle| {
            let Some(live) = self.slots.live() else {
                return false;
            };
            let layers = live.tree.borrow();
            !live.nodes.records.borrow().iter().any(|(id, node)| {
                node.focus
                    .as_ref()
                    .is_some_and(|focus| !focus.taken.get() && focus.handle == *handle)
                    && component_of(layers.current(), id)
                        .is_none_or(|component| component.as_str() != "yard.tabs")
            })
        });
        let result = focus_content(
            &self.content,
            remembered,
            Some(&self.focus),
            |window| !in_tab_bar(window),
            window,
            cx,
        );
        group.record("result", tracing::field::debug(result));
    }

    /// The children that have a tab: shown and not empty.
    fn shown(&self, state: &WindowState, cx: &App, mode: Emptiness<'_>) -> Vec<NodeId> {
        self.slots
            .nodes("children")
            .into_iter()
            .filter(|node| !empty_in(cx, state, node, mode))
            .collect()
    }

    fn reconcile_selection(&mut self, state: &WindowState, cx: &App) {
        let nodes = self.slots.nodes("children");
        self.history.retain(&nodes);
        if self.selected.as_ref().is_some_and(|id| nodes.contains(id)) {
            return;
        }
        if self.lost.is_none() {
            self.lost = self.selected.take();
        }
        // An extension may be updating a view. Only layout can confirm emptiness.
        let shown = self.shown(state, cx, Emptiness::Remembered);
        self.select_shown(&shown);
    }

    fn choose_first(&mut self, state: &WindowState, cx: &App) {
        self.history = TabHistory::default();
        self.last_shown.clear();
        self.lost = None;
        self.pending = None;
        self.selected = self
            .shown(state, cx, Emptiness::Remembered)
            .first()
            .cloned();
    }

    fn select_shown(&mut self, nodes: &[NodeId]) {
        self.selected = self.history.next(
            self.lost.as_ref().or(self.selected.as_ref()),
            &self.last_shown,
            nodes,
        );
    }

    fn confirm_selection(&mut self) {
        self.lost = None;
        if let Some(id) = &self.selected {
            self.history.activate(id);
        }
    }

    /// Selects the saved tab if it is among `nodes`, the children with a
    /// tab now. Otherwise it waits, or, when `last`, the first of `nodes` is
    /// selected. Logs the decision once.
    fn give_pending(&mut self, nodes: &[NodeId], last: bool) {
        let Some(pending) = self.pending.as_deref() else {
            return;
        };
        if let Some(node) = nodes.iter().find(|node| node.as_str() == pending) {
            tracing::debug!(tabs = %self.node, tab = %node, "tab given");
            self.selected = Some(node.clone());
        } else if last {
            tracing::debug!(tabs = %self.node, tab = pending, "saved tab has no tab");
            self.selected = nodes.first().cloned();
        } else {
            return;
        }
        self.pending = None;
        self.confirm_selection();
        self.last_shown = nodes.to_vec();
    }

    fn select(&mut self, node: NodeId, window: &mut Window, cx: &mut Context<Self>) {
        self.pending = None;
        self.lost = None;
        self.history.activate(&node);
        if self.selected.as_ref() == Some(&node) {
            return;
        }
        // Consume the outgoing tab now. A second action can already target the
        // container, and layout must not reclaim focus from a later choice.
        let outgoing = self.drawn.take();
        if let Some(source) = self.selection_source(window, cx)
            && !has_modal(window, cx)
        {
            if self.content.contains(&source, window)
                && let Some(id) = &outgoing
                && !in_tab_bar(window)
            {
                self.history.remember(id, source.downgrade());
            }
            self.focus.focus(window, cx);
        }
        self.selected = Some(node.clone());
        cx.notify();
        tracing::debug!(tabs = %self.node, tab = %node, "tab selected");
        state_changed(cx);
    }
}

fn tab_closable(state: &WindowState, node: &NodeId, item_tabs: bool, cx: &App) -> bool {
    if is_copy_id(node.as_str()) {
        return item_tabs;
    }
    let layers = state.tree.borrow();
    !component_of(layers.current(), node)
        .is_some_and(|component| cx.global::<Registry>().required.contains(component))
}

impl Render for TabsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        let Some(state) = state_of(window.window_handle().window_id(), cx) else {
            return div().into_any_element();
        };
        let nodes = self.shown(&state.borrow(), cx, Emptiness::Layout);
        self.history.retain(&nodes);
        if self.pending.is_some() {
            self.give_pending(&nodes, true);
        } else {
            self.select_shown(&nodes);
            self.confirm_selection();
        }
        self.last_shown = nodes;
        self.track_focus(window, cx);
        let nodes = &self.last_shown;
        let selected_index = nodes
            .iter()
            .position(|node| Some(node) == self.selected.as_ref());
        // As Zed's `Pane::update_active_tab`: a newly selected tab is scrolled
        // into view during the next layout.
        let mut into_view = None;
        let selected_at = self.selected.clone().zip(selected_index);
        if self.scrolled_to != selected_at {
            self.scrolled_to = selected_at.clone();
            if let Some((node, index)) = selected_at {
                self.scroll.scroll_to_item(index);
                into_view = Some((node, self.scroll.offset()));
            }
        }
        let parent = self.node.clone();

        let item_tabs = cx.global::<Registry>().item_tabs.contains_key(&self.node);
        let tabs = nodes
            .iter()
            .enumerate()
            .map(|(index, node)| {
                let entity = cx.entity().downgrade();
                let drag_tabs = entity.clone();
                let click_node = node.clone();
                let target_node = node.clone();
                let target_parent = parent.clone();
                let (label, icon, edited) = tab_title(&state.borrow(), node, cx);
                let dragged = DraggedNode {
                    node: node.clone(),
                    label: label.clone(),
                    icon,
                };
                let tab =
                    yard_ui::Tab::new(SharedString::from(node.to_string()), label).edited(edited);
                let tab = if let Some(icon) = icon {
                    tab.icon(icon)
                } else {
                    tab
                };
                let tab = if !tab_closable(&state.borrow(), node, item_tabs, cx) {
                    tab
                } else if item_tabs {
                    let tabs = parent.clone();
                    let node = node.clone();
                    tab.on_close(move |window, cx| close_item_clicked(&tabs, &node, window, cx))
                } else {
                    let node = node.clone();
                    tab.on_close(move |window, cx| tab_close::request(&node, "tab", window, cx))
                };
                tab_menu::layout(tab, node.clone(), entity.clone(), parent.clone(), item_tabs)
                    .selected(Some(node) == self.selected.as_ref())
                    .on_click(move |window, cx| {
                        entity
                            .update(cx, |tabs, cx| tabs.select(click_node.clone(), window, cx))
                            .ok(); // The click may have outlived the container.
                    })
                    .on_drag(dragged, |dragged, window, cx| {
                        tracing::debug!(node = %dragged.node, "drag started");
                        let preview = cx.new(|_| dragged.clone());
                        // GPUI's active drag is app-wide. Only its source window may cancel it.
                        if let Some(state) = state_of(window.window_handle().window_id(), cx) {
                            state.borrow_mut().tab_drag = Some(preview.downgrade());
                        }
                        preview.into()
                    })
                    .drop_side::<DraggedNode>(move |dragged, cx| {
                        let tabs = drag_tabs.upgrade()?;
                        let shown = &tabs.read(cx).last_shown;
                        match shown.iter().position(|id| id == &dragged.node) {
                            Some(from) if from == index => None,
                            Some(from) if from < index => Some(yard_ui::TabDropSide::Right),
                            _ => Some(yard_ui::TabDropSide::Left),
                        }
                    })
                    .on_drop::<DraggedNode>(move |dragged, window, cx| {
                        drop_on_tab(window, cx, &dragged.node, &target_parent, &target_node);
                    })
            })
            .collect();
        let bar_parent = self.node.clone();
        let bar_entity = cx.entity().downgrade();
        let bar = yard_ui::TabBar::new(SharedString::from(self.node.to_string()))
            .tabs(tabs)
            .track_scroll(&self.scroll)
            .focus_on_mouse_down(self.focus.clone())
            .on_drop::<DraggedNode>(move |dragged, window, cx| {
                drop_on_tab_bar(window, cx, &dragged.node, &bar_parent);
            });
        // As Zed's `render_tab_bar`: the new button at the bar's end.
        let bar = if item_tabs {
            let label = yard_i18n::t(cx, "yard_shell.new_item");
            let new_node = self.node.clone();
            let selector = self.node.clone();
            bar.end_child(
                tab_region(1, div())
                    .debug_selector(move || format!("NEW-{selector}"))
                    .child(
                        yard_ui::IconButton::new("new item", yard_ui::IconName::Plus)
                            .with_focus_handle(self.new_button.clone())
                            .aria_label(label.clone())
                            .icon_size(yard_ui::IconSize::Small)
                            .tooltip(yard_ui::Tooltip::text(label))
                            .on_click(move |window, cx| new_item_clicked(&new_node, window, cx)),
                    ),
            )
        } else {
            bar
        };
        let mut bar = bar;
        let items = items::elements(window, cx, Bar::tabs(self.node.to_string()));
        let zoom_out_index = items.len() as isize + 2;
        if !items.is_empty() {
            let append_parent = self.node.clone();
            let padding = yard_ui::Space::S6.rems(cx);
            bar =
                bar.end_child(
                    yard_ui::h_flex()
                        .id("tabs-items-drop-target")
                        .flex_none()
                        .h_full()
                        .gap(yard_ui::Space::S4.rems(cx))
                        // Include Zed's trailing padding without adding space to the bar.
                        .pr(padding)
                        .mr(-padding)
                        .drag_over::<DraggedNode>(|style, _, _, cx| {
                            style.bg(yard_ui::palette(cx).drop_target)
                        })
                        .on_drop::<DraggedNode>(move |dragged, window, cx| {
                            drop_on_tab_bar(window, cx, &dragged.node, &append_parent);
                        })
                        .children(items.into_iter().enumerate().map(|(index, item)| {
                            tab_region(index as isize + 2, div()).child(item)
                        })),
                );
        }
        if state.borrow().zoomed.as_ref() == Some(&self.node) {
            bar = bar.end_child(
                tab_region(zoom_out_index, div()).child(zoom_out_button(&self.node, cx)),
            );
        }
        let content = div().flex().flex_col().size_full();
        content
            .on_children_prepainted(move |children_bounds, _, cx| {
                // Fails only when the tab bar view has gone.
                bar_entity
                    .update(cx, |tabs, _| {
                        if let Some(&bounds) = children_bounds.first() {
                            tabs.bar_bounds = Some(bounds);
                        }
                        let offset = tabs.scroll.offset();
                        if let Some((node, before)) = &into_view
                            && offset != *before
                        {
                            tracing::debug!(tabs = %tabs.node, node = %node, "tab scrolled into view");
                        }
                        tabs.seen_offset = offset;
                    })
                    .ok();
            })
            .on_scroll(cx.listener(|tabs, _: &ScrollEvent, _, _| {
                let offset = tabs.scroll.offset();
                if offset != tabs.seen_offset {
                    tabs.seen_offset = offset;
                    tracing::trace!(tabs = %tabs.node, offset = ?offset.x, "tab bar scrolled");
                }
            }))
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .tab_group()
                    .key_context("LayoutTabBar")
                    .child(bar),
            )
            .children(
                selected_index
                    .and_then(|index| nodes.get(index))
                    .and_then(|node| self.slots.nodes.upgrade()?.view(node))
                    .map(|view| {
                        tab_region(1, div().flex_1().min_h_0())
                            .track_focus(&self.content)
                            .child(view)
                    }),
            )
            .into_any_element()
    }
}

fn tab_title(
    layout_state: &WindowState,
    node: &NodeId,
    cx: &App,
) -> (SharedString, Option<yard_ui::IconName>, bool) {
    node_title(layout_state, node, cx)
        .unwrap_or_else(|| (SharedString::from(node.to_string()), None, false))
}

fn node_title(
    layout_state: &WindowState,
    node: &NodeId,
    cx: &App,
) -> Option<(SharedString, Option<yard_ui::IconName>, bool)> {
    let registry = cx.global::<Registry>();
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let component = node_of(layers.current(), node).map(|node| &node.component)?;
    let reader = registry.titles.get(component)?;
    let wrapped = layout_state
        .nodes
        .view(node)?
        .downcast::<NodeView>()
        .expect("the registry stores node views");
    match reader(&wrapped.read(cx).view, cx) {
        Some((title, icon, edited)) => {
            tracing::trace!(node = %node, found = true, "tab title");
            Some((title, icon, edited))
        }
        None => {
            if !std::mem::replace(&mut layout_state.nodes.entry(node).title_error, true) {
                log::error!("view of node {node} is not the type that gives its title");
            }
            tracing::trace!(node = %node, found = false, "view of node {node} is not the type that gives its title");
            None
        }
    }
}

/// How a node's emptiness is found.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Emptiness<'a> {
    /// Asks the views, as a container lays out, once per node and frame, and
    /// logs what it reads.
    Layout,
    /// Asks the views and logs nothing.
    Ask,
    /// Asks the views and logs nothing, except the view of this node, which
    /// is being updated: its emptiness is what the last layout read.
    AskBesides(&'a NodeId),
    /// Takes what the last layout read, so that work which may run while an
    /// extension's view is being updated never reads that view.
    Remembered,
}

/// The window's root and the shell's frame are never empty.
fn never_empty(tree: &Tree, node: &NodeId) -> bool {
    is_frame_node(node)
        || NodeId::parse("body").is_ok_and(|body| {
            tree.slots(&body)
                .any(|(_, children)| children.iter().any(|child| &child.id == node))
        })
}

/// Whether a node is empty, and whether it can be: its component said it
/// can be, or it is a container with a child that can be. A container is
/// empty when it has children, at least one of them is empty, and every
/// other one is hidden.
fn node_emptiness(
    registry: &Registry,
    layout_state: &WindowState,
    tree: &Tree,
    node: &NodeId,
    mode: Emptiness<'_>,
    cx: &App,
) -> (bool, bool) {
    if mode == Emptiness::Layout
        && let Some(laid_out) = layout_state
            .nodes
            .records
            .borrow()
            .get(node)
            .and_then(|r| r.laid_out)
    {
        return laid_out;
    }
    let component = component_of(tree, node);
    let (mut empty, mut can) = match component.and_then(|component| registry.empties.get(component))
    {
        None => (false, false),
        Some(reader) => {
            let remembered = match mode {
                Emptiness::Remembered => true,
                Emptiness::AskBesides(leased) => leased == node,
                Emptiness::Layout | Emptiness::Ask => false,
            };
            let empty = if remembered {
                layout_state
                    .nodes
                    .records
                    .borrow()
                    .get(node)
                    .and_then(|r| r.emptiness)
                    .unwrap_or(false)
            } else {
                read_view_empty(layout_state, node, reader, cx)
            };
            (empty, true)
        }
    };
    if component.is_some_and(|component| {
        matches!(component.as_str(), "yard.row" | "yard.column" | "yard.tabs")
    }) {
        let children: Vec<NodeId> =
            slot_nodes(tree, &layout_state.item_children.borrow(), node, "children")
                .into_iter()
                .filter(|child| layout_state.nodes.has_view(child))
                .collect();
        let mut any_empty = false;
        let mut none_shown = true;
        for child in &children {
            let (child_empty, child_can) =
                node_emptiness(registry, layout_state, tree, child, mode, cx);
            can |= child_can;
            any_empty |= child_empty;
            none_shown &= child_empty || hidden(tree, child);
        }
        empty |= !children.is_empty() && any_empty && none_shown;
    }
    if empty && never_empty(tree, node) {
        empty = false;
    }
    if mode == Emptiness::Layout {
        let previous = {
            let mut nodes = layout_state.nodes.records.borrow_mut();
            nodes.get_mut(node).and_then(|runtime| {
                runtime.laid_out = Some((empty, can));
                std::mem::replace(&mut runtime.emptiness, can.then_some(empty))
            })
        };
        if can {
            tracing::trace!(node = %node, empty, "empty");
        }
        if previous.is_some_and(|previous| previous != empty) {
            tracing::debug!(node = %node, empty, "emptiness changed");
        }
    }
    (empty, can)
}

fn read_view_empty(
    layout_state: &WindowState,
    node: &NodeId,
    reader: &EmptyReader,
    cx: &App,
) -> bool {
    let Some(view) = layout_state.nodes.view(node) else {
        return false;
    };
    let wrapped = view
        .downcast::<NodeView>()
        .expect("the registry stores node views");
    match reader(&wrapped.read(cx).view, cx) {
        Some(empty) => empty,
        None => {
            if !std::mem::replace(&mut layout_state.nodes.entry(node).empty_error, true) {
                log::error!("view of node {node} is not the type that says whether it is empty");
            }
            tracing::trace!("view of node {node} is not the type that says whether it is empty");
            false
        }
    }
}

fn empty_in(cx: &App, layout_state: &WindowState, node: &NodeId, mode: Emptiness<'_>) -> bool {
    let Some(registry) = cx.try_global::<Registry>() else {
        return false;
    };
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    node_emptiness(registry, layout_state, layers.current(), node, mode, cx).0
}

/// Returns whether a node in `window` is empty now: its view says so, or it is
/// a container whose children are all empty or hidden.
pub fn is_empty(window: &Window, cx: &App, node: &str) -> bool {
    let Some(state) = query_state(window, cx) else {
        return false;
    };
    let state = state.borrow();
    state
        .nodes
        .runtime_id(node)
        .is_some_and(|node| empty_in(cx, &state, &node, Emptiness::Ask))
}

fn current_location(tree: &Tree, target: &NodeId) -> Option<(NodeId, SlotName, usize, usize)> {
    fn find(
        tree: &Tree,
        parent: &NodeId,
        target: &NodeId,
    ) -> Option<(NodeId, SlotName, usize, usize)> {
        for (slot, children) in tree.slots(parent) {
            if let Some(index) = children.iter().position(|child| &child.id == target) {
                return Some((parent.clone(), slot.clone(), index, children.len()));
            }
            for child in children {
                if let Some(found) = find(tree, &child.id, target) {
                    return Some(found);
                }
            }
        }
        None
    }
    find(tree, &tree.root()?.id, &template_id(target))
}

fn slot_index_of(tree: &Tree, parent: &NodeId, slot: &str, child_id: &NodeId) -> Option<usize> {
    tree.slots(parent)
        .find(|(name, _)| name.as_str() == slot)
        .and_then(|(_, children)| children.iter().position(|child| &child.id == child_id))
}

fn is_own_position(tree: &Tree, node: &NodeId, parent: &NodeId, slot: &str, index: usize) -> bool {
    current_location(tree, node).is_some_and(|(cur_parent, cur_slot, cur_index, cur_len)| {
        &cur_parent == parent && cur_slot.as_str() == slot && index.min(cur_len - 1) == cur_index
    })
}

fn drop_on_tab(
    window: &mut Window,
    cx: &mut App,
    node: &NodeId,
    parent: &NodeId,
    target_tab: &NodeId,
) {
    let _window_scope = window_scope(window, cx);
    refresh_after_drop(window);
    let Some(state) = state_of(window.window_handle().window_id(), cx) else {
        return;
    };
    if is_copy_id(node.as_str()) || live_copy(&state.borrow(), node.as_str()) {
        shell_move(&state, window, cx, node, parent, 0);
        return;
    }
    let index = {
        let tree_handle = state.borrow().tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let Some(index) = slot_index_of(tree, parent, "children", target_tab) else {
            return;
        };
        if is_own_position(tree, node, parent, "children", index) {
            tracing::debug!(node = %node, "drop ignored");
            return;
        }
        index
    };
    shell_move(&state, window, cx, node, parent, index);
}

fn drop_on_tab_bar(window: &mut Window, cx: &mut App, node: &NodeId, parent: &NodeId) {
    let _window_scope = window_scope(window, cx);
    refresh_after_drop(window);
    let Some(state) = state_of(window.window_handle().window_id(), cx) else {
        return;
    };
    {
        let tree_handle = state.borrow().tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        if is_own_position(tree, node, parent, "children", usize::MAX) {
            tracing::debug!(node = %node, "drop ignored");
            return;
        }
    }
    shell_move(&state, window, cx, node, parent, usize::MAX);
}

fn drop_on_edge(
    state: &Rc<RefCell<WindowState>>,
    window: &mut Window,
    cx: &mut App,
    node: &NodeId,
    split_id: &NodeId,
    shown_index: usize,
    edge: Edge,
) {
    refresh_after_drop(window);
    let shown_child = state
        .borrow()
        .splits
        .iter()
        .filter_map(|weak| weak.upgrade())
        .find(|split| &split.read(cx).node == split_id)
        .and_then(|split| split.read(cx).shown_nodes.get(shown_index).cloned());
    let Some(shown_child) = shown_child else {
        return;
    };
    let index = {
        let tree_handle = state.borrow().tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let Some(slot_pos) = slot_index_of(tree, split_id, "children", &shown_child) else {
            return;
        };
        let gap = match edge {
            Edge::Before => slot_pos,
            Edge::After => slot_pos + 1,
        };
        let index = match current_location(tree, node) {
            Some((cur_parent, cur_slot, cur_index, _))
                if &cur_parent == split_id
                    && cur_slot.as_str() == "children"
                    && cur_index < gap =>
            {
                gap - 1
            }
            _ => gap,
        };
        if is_own_position(tree, node, split_id, "children", index) {
            tracing::debug!(node = %node, "drop ignored");
            return;
        }
        index
    };
    shell_move(state, window, cx, node, split_id, index);
}

/// A position as a log field: an index logs as its number.
fn index_field(at: &Position) -> String {
    match at {
        Position::Last => "last".into(),
        Position::First => "first".into(),
        Position::Index(index) => index.to_string(),
        Position::Before(node) => format!("before {node}"),
        Position::After(node) => format!("after {node}"),
    }
}

fn shell_move(
    state: &Rc<RefCell<WindowState>>,
    window: &mut Window,
    cx: &mut App,
    node: &NodeId,
    parent: &NodeId,
    index: usize,
) {
    tab_operation(
        state,
        cx,
        Some(window),
        Operation::Move {
            node: node.clone(),
            parent: parent.clone(),
            slot: SlotName::parse("children").unwrap(),
            at: Position::Index(index),
        },
    );
}

fn tab_operation(
    state: &Rc<RefCell<WindowState>>,
    cx: &mut App,
    window: Option<&mut Window>,
    operation: Operation,
) -> bool {
    let (op, node) = layout_operation(&operation);
    let span = tracing::info_span!("layout-op", op, node = node.as_str(), extension = "yard");
    let _group = span.enter();
    apply_layout_batch(state, cx, window, vec![operation], &span)
}

fn apply_layout_batch(
    state: &Rc<RefCell<WindowState>>,
    cx: &mut App,
    window: Option<&mut Window>,
    operations: Vec<Operation>,
    span: &tracing::Span,
) -> bool {
    let (applied, closed, focus, snapshot) = {
        let state = state.borrow();
        let check = |tree: &Tree, operation: &Operation| {
            layout_rule(cx.global::<Registry>(), &state, tree, "yard", operation)
                .inspect_err(|error| error.log(operation))
        };
        let Ok(operations) = pane_cleanup::plan(&state.tree.borrow(), operations, check) else {
            return false;
        };
        let closed = match &operations[0] {
            Operation::Remove { node } => Some(node.clone()),
            _ => None,
        };
        let focus = closed
            .as_ref()
            .and_then(|node| FocusAfterHide::before_close(&state, node, &operations));
        let snapshot = closed
            .as_ref()
            .and_then(|node| tab_close::ClosedTab::capture(node, &state, cx));
        let Ok(applied) = state.tree.borrow_mut().apply_all(operations, check) else {
            return false;
        };
        (applied, closed, focus, snapshot)
    };
    if let Some(snapshot) = snapshot {
        snapshot.remember(&mut state.borrow_mut());
    }
    layout_changed(
        state,
        LayoutChange::Tabs {
            applied,
            closed,
            focus,
        },
        window,
        cx,
        span,
    );
    true
}

/// Returns a node's own visibility flag in `window`.
pub fn is_hidden(window: &Window, cx: &App, node: &str) -> bool {
    query_state(window, cx).is_some_and(|state| hidden_in(&state.borrow(), node))
}

fn hidden_in(layout_state: &WindowState, node: &str) -> bool {
    let id = if is_copy_id(node) || live_copy(layout_state, node) {
        node.split_once('@')
            .and_then(|(template, _)| NodeId::parse(template).ok())
    } else {
        NodeId::parse(node).ok()
    };
    id.is_some_and(|node| layout_state.tree.borrow().current().is_hidden(&node))
}

/// Returns the number of recorded runtime layout operations in `window`.
pub fn user_layer_len(window: &Window, cx: &App) -> usize {
    let Some(state) = query_state(window, cx) else {
        return 0;
    };
    let layout_state = state.borrow();
    layout_state.tree.borrow().user_layer().len()
}

/// Sets the file where the user layer is saved and from which it is restored.
pub fn set_layout_file(cx: &mut App, path: PathBuf) {
    tracing::debug!(path = %path.display(), "layout file set");
    cx.default_global::<SavedFiles>();
    cx.default_global::<Registry>().layout_file = Some(path);
    check_open_layout_file(cx);
}

/// Sets the default title for windows that inherit the application's title.
pub fn set_window_title(cx: &mut App, title: impl Into<SharedString>) {
    let title = title.into();
    if title.contains('\0') {
        tracing::info!(reason = "nul-character", "application window title refused");
        return;
    }

    if application_window_title(cx) == Some(&title) {
        return;
    }

    let registry = cx.default_global::<Registry>();
    registry.window_title = Some(title);
    if registry.window_title_pending.is_some() {
        return;
    }
    registry.window_title_pending = Some(BTreeMap::new());

    // Wait until GPUI can lend out every window, then apply the latest title.
    cx.defer(|cx| {
        let registry = cx.global_mut::<Registry>();
        let titled_windows = registry.window_title_pending.take().unwrap_or_default();
        if let Some(title) = registry.window_title.clone() {
            for handle in cx.windows() {
                let id = handle.window_id();
                let owns_title =
                    state_of(id, cx).is_some_and(|state| state.borrow().own_title.is_some());
                if !owns_title && titled_windows.get(&id) != Some(&title) {
                    // Fails only when the window has gone.
                    cx.update_window(handle, |_, window, _| window.set_window_title(&title))
                        .ok();
                }
            }
            cx.refresh_windows();
        }
    });
}

/// Returns the title that newly created windows inherit from the application.
#[doc(hidden)]
pub fn application_window_title(cx: &App) -> Option<&SharedString> {
    cx.try_global::<Registry>()?.window_title.as_ref()
}

fn effective_window_title(window: &Window, cx: &App) -> Option<SharedString> {
    state_of(window.window_handle().window_id(), cx)
        .and_then(|state| state.borrow().own_title.clone())
        .or_else(|| application_window_title(cx).cloned())
}

pub(crate) fn set_own_window_title(window: &mut Window, title: Option<SharedString>, cx: &mut App) {
    let id = window.window_handle().window_id();
    let title = title.filter(|title| !title.trim().is_empty());
    let _group = tracing::info_span!(
        "window-title-set",
        window = id.as_u64(),
        own = title.is_some()
    )
    .entered();
    if title.as_ref().is_some_and(|title| title.contains('\0')) {
        tracing::info!(reason = "nul-character", "window title refused");
        return;
    }
    if let Some(state) = state_of(id, cx) {
        state.borrow_mut().own_title = title;
        let effective = effective_window_title(window, cx).unwrap_or_default();
        window.set_window_title(&effective);
        window.refresh();
    }
}

/// Initializes the shell registry and registers its built-in strings.
pub fn init(cx: &mut App) {
    cx.default_global::<SavedFiles>();
    let registry = cx.default_global::<Registry>();
    if std::mem::replace(&mut registry.catalogs_registered, true) {
        return;
    }
    window_activation::init(cx);
    set_app_action_handler(cx, |_: &ShowApp, cx| show_app(cx));
    set_app_action_handler(cx, |_: &NewWindow, cx| new_window(cx));
    set_app_action_handler(cx, |_: &CopySystemInfo, cx| system_info::copy(None, cx));
    #[cfg(target_os = "macos")]
    {
        set_app_action_handler(cx, |_: &HideApp, cx| {
            let _group = tracing::info_span!("app-hide").entered();
            tracing::debug!("hiding the application");
            if !cx.is_test() {
                cx.hide();
            }
        });
        set_app_action_handler(cx, |_: &HideOthers, cx| {
            let _group = tracing::info_span!("app-hide-others").entered();
            tracing::debug!("hiding other applications");
            if !cx.is_test() {
                cx.hide_other_apps();
            }
        });
        set_app_action_handler(cx, |_: &ShowAll, cx| {
            let _group = tracing::info_span!("app-show-all").entered();
            tracing::debug!("showing all applications");
            if !cx.is_test() {
                cx.unhide_other_apps();
            }
        });
    }
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        // register logs a catalog it cannot read.
        yard_i18n::register(cx, "yard_shell", locale, catalog).ok();
    }
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    crate::menu_bar::register_menu_bar(cx);
}

/// Binds the shell's default keys, including the application-wide quit key.
pub fn bind_default_keys(cx: &mut App) {
    let tab_keys: [(&str, Box<dyn Action>, Option<&str>); 4] = [
        ("ctrl-tab", Box::new(SelectNextPage), Some("Shell")),
        (
            "ctrl-shift-tab",
            Box::new(SelectPreviousPage),
            Some("Shell"),
        ),
        (
            if cfg!(target_os = "macos") {
                "cmd-w"
            } else {
                "ctrl-w"
            },
            Box::new(CloseTab),
            Some("Shell"),
        ),
        (
            if cfg!(target_os = "macos") {
                "cmd-shift-t"
            } else {
                "ctrl-shift-t"
            },
            Box::new(ReopenClosedTab),
            Some("Shell"),
        ),
    ];
    #[cfg(target_os = "macos")]
    const DEFAULT_KEYS: &[(&str, LayoutAction)] = &[
        ("shift-escape", LayoutAction::ToggleZoom),
        ("cmd-}", LayoutAction::SelectNextTab),
        ("alt-cmd-right", LayoutAction::SelectNextTab),
        ("cmd-{", LayoutAction::SelectPreviousTab),
        ("alt-cmd-left", LayoutAction::SelectPreviousTab),
        ("cmd-k cmd-left", LayoutAction::FocusLeft),
        ("cmd-k cmd-right", LayoutAction::FocusRight),
        ("cmd-k cmd-up", LayoutAction::FocusUp),
        ("cmd-k cmd-down", LayoutAction::FocusDown),
        ("cmd-k left", LayoutAction::SplitLeft),
        ("cmd-k right", LayoutAction::SplitRight),
        ("cmd-k up", LayoutAction::SplitUp),
        ("cmd-k down", LayoutAction::SplitDown),
        ("cmd-k shift-left", LayoutAction::MoveTabLeft),
        ("cmd-k shift-right", LayoutAction::MoveTabRight),
        ("cmd-k shift-up", LayoutAction::MoveTabUp),
        ("cmd-k shift-down", LayoutAction::MoveTabDown),
    ];
    #[cfg(not(target_os = "macos"))]
    const DEFAULT_KEYS: &[(&str, LayoutAction)] = &[
        ("shift-escape", LayoutAction::ToggleZoom),
        ("ctrl-pagedown", LayoutAction::SelectNextTab),
        ("ctrl-pageup", LayoutAction::SelectPreviousTab),
        ("ctrl-k ctrl-left", LayoutAction::FocusLeft),
        ("ctrl-k ctrl-right", LayoutAction::FocusRight),
        ("ctrl-k ctrl-up", LayoutAction::FocusUp),
        ("ctrl-k ctrl-down", LayoutAction::FocusDown),
        ("ctrl-k left", LayoutAction::SplitLeft),
        ("ctrl-k right", LayoutAction::SplitRight),
        ("ctrl-k up", LayoutAction::SplitUp),
        ("ctrl-k down", LayoutAction::SplitDown),
        ("ctrl-k shift-left", LayoutAction::MoveTabLeft),
        ("ctrl-k shift-right", LayoutAction::MoveTabRight),
        ("ctrl-k shift-up", LayoutAction::MoveTabUp),
        ("ctrl-k shift-down", LayoutAction::MoveTabDown),
    ];
    #[cfg(target_os = "macos")]
    let standard_menu_keys: [(&str, Box<dyn Action>, Option<&str>); 5] = [
        ("cmd-shift-w", Box::new(CloseWindow), Some("Shell")),
        ("cmd-m", Box::new(Minimize), Some("Shell")),
        ("cmd-h", Box::new(HideApp), None),
        ("alt-cmd-h", Box::new(HideOthers), None),
        ("ctrl-cmd-f", Box::new(ToggleFullScreen), Some("Shell")),
    ];
    #[cfg(not(target_os = "macos"))]
    let standard_menu_keys: [(&str, Box<dyn Action>, Option<&str>); 2] = [
        ("ctrl-shift-w", Box::new(CloseWindow), Some("Shell")),
        ("f11", Box::new(ToggleFullScreen), Some("Shell")),
    ];
    #[cfg(target_os = "macos")]
    let undo_keys: [(&str, Box<dyn Action>, Option<&str>); 2] = [
        ("cmd-z", Box::new(Undo), Some("Shell")),
        ("cmd-shift-z", Box::new(Redo), Some("Shell")),
    ];
    #[cfg(not(target_os = "macos"))]
    let undo_keys: [(&str, Box<dyn Action>, Option<&str>); 3] = [
        ("ctrl-z", Box::new(Undo), Some("Shell")),
        ("ctrl-y", Box::new(Redo), Some("Shell")),
        ("ctrl-shift-z", Box::new(Redo), Some("Shell")),
    ];
    #[cfg(target_os = "macos")]
    let size_keys: [(&str, Box<dyn Action>, Option<&str>); 4] = [
        ("cmd-=", Box::new(IncreaseInterfaceSize), Some("Shell")),
        ("cmd-+", Box::new(IncreaseInterfaceSize), Some("Shell")),
        ("cmd--", Box::new(DecreaseInterfaceSize), Some("Shell")),
        ("cmd-0", Box::new(ResetInterfaceSize), Some("Shell")),
    ];
    #[cfg(not(target_os = "macos"))]
    let size_keys: [(&str, Box<dyn Action>, Option<&str>); 4] = [
        ("ctrl-=", Box::new(IncreaseInterfaceSize), Some("Shell")),
        ("ctrl-+", Box::new(IncreaseInterfaceSize), Some("Shell")),
        ("ctrl--", Box::new(DecreaseInterfaceSize), Some("Shell")),
        ("ctrl-0", Box::new(ResetInterfaceSize), Some("Shell")),
    ];
    const PANE_SIZE_KEYS: &[(&str, LayoutAction)] = &[
        ("ctrl-alt-=", LayoutAction::GrowPaneWidth),
        ("ctrl-alt--", LayoutAction::ShrinkPaneWidth),
        ("ctrl-alt-+", LayoutAction::GrowPaneHeight),
        ("ctrl-alt-_", LayoutAction::ShrinkPaneHeight),
        ("ctrl-alt-0", LayoutAction::ResetPaneSizes),
    ];
    let count = DEFAULT_KEYS.len()
        + PANE_SIZE_KEYS.len()
        + size_keys.len()
        + 5
        + standard_menu_keys.len()
        + undo_keys.len()
        + tab_keys.len();
    let _group = tracing::info_span!("keys-bind", count).entered();
    let mut keys: Vec<(&str, Box<dyn Action>, Option<&str>)> = DEFAULT_KEYS
        .iter()
        .chain(PANE_SIZE_KEYS)
        .map(|&(keys, action)| (keys, action.boxed(), Some("Shell")))
        .collect();
    keys.extend(size_keys);
    keys.push(("tab", Box::new(FocusNext), Some("Shell")));
    keys.push(("shift-tab", Box::new(FocusPrevious), Some("Shell")));
    keys.push(("escape", Box::new(Dismiss), Some("ModalLayer")));
    #[cfg(target_os = "macos")]
    let quit_key = "cmd-q";
    #[cfg(not(target_os = "macos"))]
    let quit_key = "ctrl-q";
    keys.push((quit_key, Box::new(Quit), None));
    #[cfg(target_os = "macos")]
    let new_window_key = "cmd-shift-n";
    #[cfg(not(target_os = "macos"))]
    let new_window_key = "ctrl-shift-n";
    keys.push((new_window_key, Box::new(NewWindow), Some("Shell")));
    keys.extend(standard_menu_keys);
    keys.extend(undo_keys);
    keys.extend(tab_keys);
    register_shell_keys(cx, keys);
}

/// Registers the shell's default bindings with the keymap, which keeps them
/// to build them again for another keyboard layout, and logs each one bound.
pub(crate) fn register_shell_keys(cx: &mut App, keys: Vec<(&str, Box<dyn Action>, Option<&str>)>) {
    let specs: Vec<_> = keys
        .into_iter()
        .map(|(keys, action, context)| {
            yard_keymap::BindingSpec::new(keys, action, context, yard_keymap::BindingSource::Shell)
        })
        .collect();
    let bound = yard_keymap::register_bindings(cx, specs.clone());
    for (spec, bound) in specs.iter().zip(bound) {
        if bound {
            tracing::debug!(
                keys = spec.keystrokes.as_str(),
                action = spec.action_name,
                context = spec.context.as_deref().unwrap_or(""),
                "bound"
            );
        }
    }
}

/// Returns the node currently filling the body of `window`.
pub fn zoomed(window: &Window, cx: &App) -> Option<String> {
    query_state(window, cx).and_then(|state_handle| {
        let layout_state = state_handle.borrow();
        layout_state.zoomed.as_ref().map(ToString::to_string)
    })
}

/// Returns the node currently shown by a tabs container in `window`.
pub fn selected_tab(window: &Window, cx: &App, tabs: &str) -> Option<NodeId> {
    let state = query_state(window, cx)?;
    let node = NodeId::parse(tabs).ok()?;
    state
        .borrow()
        .tabs
        .iter()
        .filter_map(|tabs| tabs.upgrade())
        .find_map(|tabs| {
            let tabs = tabs.read(cx);
            (tabs.node == node).then(|| tabs.selected.clone()).flatten()
        })
}

fn layout_action(action: LayoutAction, node: Option<&NodeId>, window: &mut Window, cx: &mut App) {
    use pane_keys::PaneAction;
    let _window_scope = window_scope(window, cx);
    let _group = tracing::info_span!(
        "layout-action",
        action = action.name(),
        node = node.map_or("none", NodeId::as_str),
    )
    .entered();
    // The root's layout is hidden under a page: it takes no layout action.
    if pages::refuses_layout_actions(window, cx) {
        return;
    }
    let Some(node) = node else {
        tracing::info!(reason = "no node has the focus", "refused");
        return;
    };
    let Some(state) = state_of(window.window_handle().window_id(), cx) else {
        return;
    };
    let step = window.rem_size() * 2.;
    let mut pane = |action| match pane_keys::run(&state, action, node, window, cx) {
        Ok(()) => true,
        Err(reason) => {
            tracing::info!(reason, "refused");
            false
        }
    };
    let applied = match action {
        LayoutAction::ToggleZoom => {
            let previous = state.borrow().zoomed.clone();
            if previous.is_some() {
                zoom_out("yard", &state, Some(window), cx);
            } else {
                zoom("yard", &state, Some(window), cx, node.as_str());
            }
            state.borrow().zoomed != previous
        }
        LayoutAction::Hide => {
            set_hidden("yard", &state, Some(window), cx, node.as_str(), true);
            let layout_state = state.borrow();
            !is_copy_id(node.as_str())
                && !live_copy(&layout_state, node.as_str())
                && hidden_in(&layout_state, node.as_str())
        }
        LayoutAction::FocusLeft
        | LayoutAction::FocusRight
        | LayoutAction::FocusUp
        | LayoutAction::FocusDown => {
            focus_by_direction(&state, action, node, window, cx);
            return;
        }
        LayoutAction::SelectNextTab | LayoutAction::SelectPreviousTab => select_adjacent_tab(
            &state,
            cx,
            window,
            node,
            matches!(action, LayoutAction::SelectNextTab),
        ),
        LayoutAction::SplitLeft => pane(PaneAction::Split(DropZone::Left)),
        LayoutAction::SplitRight => pane(PaneAction::Split(DropZone::Right)),
        LayoutAction::SplitUp => pane(PaneAction::Split(DropZone::Top)),
        LayoutAction::SplitDown => pane(PaneAction::Split(DropZone::Bottom)),
        LayoutAction::MoveTabLeft => pane(PaneAction::MoveTab(DropZone::Left)),
        LayoutAction::MoveTabRight => pane(PaneAction::MoveTab(DropZone::Right)),
        LayoutAction::MoveTabUp => pane(PaneAction::MoveTab(DropZone::Top)),
        LayoutAction::MoveTabDown => pane(PaneAction::MoveTab(DropZone::Bottom)),
        LayoutAction::GrowPaneWidth => pane(PaneAction::Resize(Axis::Horizontal, step)),
        LayoutAction::ShrinkPaneWidth => pane(PaneAction::Resize(Axis::Horizontal, -step)),
        LayoutAction::GrowPaneHeight => pane(PaneAction::Resize(Axis::Vertical, step)),
        LayoutAction::ShrinkPaneHeight => pane(PaneAction::Resize(Axis::Vertical, -step)),
        LayoutAction::ResetPaneSizes => pane(PaneAction::Reset),
    };
    if applied {
        tracing::debug!("done");
    }
}

fn focus_by_direction(
    state: &Rc<RefCell<WindowState>>,
    action: LayoutAction,
    node: &NodeId,
    window: &mut Window,
    cx: &mut App,
) {
    let bounds = state.borrow().nodes.bounds(node);
    let Some(bounds) = bounds else {
        tracing::info!(reason = "no bounds for the focused node", "refused");
        return;
    };
    focus_from_bounds(state, action, bounds, window, cx);
}

/// Moves the focus to the node or the bar item next to `bounds` in the
/// action's direction.
fn focus_from_bounds(
    state: &Rc<RefCell<WindowState>>,
    action: LayoutAction,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let (edge, reason) = match action {
        LayoutAction::FocusLeft => (DropZone::Left, "no node on the left"),
        LayoutAction::FocusRight => (DropZone::Right, "no node on the right"),
        LayoutAction::FocusUp => (DropZone::Top, "no node above"),
        LayoutAction::FocusDown => (DropZone::Bottom, "no node below"),
        _ => unreachable!(),
    };
    let (target, point) = neighbour(&state.borrow(), edge, bounds, window, cx);
    // Moving the focus calls observers that may change the layout, so no
    // borrow of the state is held over it.
    match target {
        Some(Neighbour::Node(target)) => {
            let handle = state
                .borrow()
                .nodes
                .focus(&target)
                .map(|focus| focus.handle.clone());
            if let Some(handle) = handle {
                handle.focus(window, cx);
                tracing::debug!(target = %target, "done");
                return;
            }
        }
        Some(Neighbour::Item(item)) => {
            item.focus(window, cx);
            tracing::debug!(target = "item", "done");
            return;
        }
        None => {}
    }
    tracing::info!(reason, bounds = ?bounds, point = ?point, "refused");
}

enum Neighbour {
    Node(NodeId),
    Item(FocusHandle),
}

fn neighbour(
    layout_state: &WindowState,
    edge: DropZone,
    bounds: Bounds<Pixels>,
    window: &Window,
    cx: &App,
) -> (Option<Neighbour>, Point<Pixels>) {
    let registry = cx.global::<Registry>();
    let center = bounds.center();
    let distance = gpui::px(4.);
    let mut point = match edge {
        DropZone::Left => Point::new(bounds.left() - distance, center.y),
        DropZone::Right => Point::new(bounds.right() + distance, center.y),
        DropZone::Top => Point::new(center.x, bounds.top() - distance),
        DropZone::Bottom => Point::new(center.x, bounds.bottom() + distance),
        DropZone::Center => unreachable!(),
    };
    let mut shown = BTreeSet::new();
    find_in_drawn::<()>(registry, layout_state, cx, |node| {
        shown.insert(node.clone());
        None
    });
    let window_bounds = Bounds::new(Point::default(), window.viewport_size());
    let target = loop {
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let mut inside_shown = window_bounds.contains(&point);
        let target = find_in_drawn(registry, layout_state, cx, |candidate| {
            let candidate_bounds = layout_state.nodes.bounds(candidate);
            inside_shown |= candidate_bounds.is_some_and(|bounds| bounds.contains(&point));
            let container = component_of(tree, candidate).is_some_and(|component| {
                matches!(
                    component.as_str(),
                    "yard.row"
                        | "yard.column"
                        | "yard.tabs"
                        | "yard.window"
                        | "yard.title_bar"
                        | "yard.status_bar"
                        | "yard.body"
                )
            });
            let has_shown_child = tree
                .slots(candidate)
                .any(|(_, children)| children.iter().any(|child| shown.contains(&child.id)));
            if container || has_shown_child {
                return None;
            }
            let bounds = layout_state.nodes.bounds(candidate);
            tracing::trace!(candidate = %candidate, bounds = ?bounds, "considered");
            bounds
                .is_some_and(|bounds| bounds.contains(&point))
                .then(|| candidate.clone())
        });
        let item = if target.is_none() {
            items::item_at(cx, window, point)
        } else {
            None
        };
        if target.is_some() || item.is_some() || !inside_shown {
            break target.map(Neighbour::Node).or(item.map(Neighbour::Item));
        }
        match edge {
            DropZone::Left => point.x -= distance,
            DropZone::Right => point.x += distance,
            DropZone::Top => point.y -= distance,
            DropZone::Bottom => point.y += distance,
            DropZone::Center => unreachable!(),
        }
    };
    (target, point)
}

fn tabs_around(layout_state: &WindowState, node: &NodeId, cx: &App) -> Option<Entity<TabsView>> {
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let tree = layers.current();
    let mut current = node.clone();
    loop {
        if component_of(tree, &current).is_some_and(|component| component.as_str() == "yard.tabs") {
            break layout_state
                .tabs
                .iter()
                .filter_map(|tabs| tabs.upgrade())
                .find(|tabs| tabs.read(cx).node == current);
        }
        let Some((parent, _, _, _)) = current_location(tree, &current) else {
            break None;
        };
        current = parent;
    }
}

fn select_adjacent_tab(
    state_handle: &Rc<RefCell<WindowState>>,
    cx: &mut App,
    window: &mut Window,
    node: &NodeId,
    next: bool,
) -> bool {
    let Some(tabs) = tabs_around(&state_handle.borrow(), node, cx) else {
        tracing::info!(reason = "no tabs container holds it", "refused");
        return false;
    };
    tabs.update(cx, |tabs, cx| {
        // The focused node's view is being updated by this action: every
        // other child's emptiness is read now.
        let nodes = tabs.shown(&state_handle.borrow(), cx, Emptiness::AskBesides(node));
        tabs.select_shown(&nodes);
        if nodes.is_empty() {
            tracing::info!(reason = "no tabs", "refused");
            return false;
        }
        if nodes.len() == 1 {
            tracing::info!(reason = "one tab", "refused");
            return false;
        }
        let Some(index) = nodes
            .iter()
            .position(|node| Some(node) == tabs.selected.as_ref())
        else {
            return false;
        };
        let adjacent = if next {
            (index + 1) % nodes.len()
        } else {
            (index + nodes.len() - 1) % nodes.len()
        };
        let zoom_inside = {
            let layout_state = state_handle.borrow();
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            layout_state
                .zoomed
                .as_ref()
                .is_some_and(|node| has_ancestor(tree, node, tabs.node.as_str()))
        };
        if zoom_inside {
            // A zoomed descendant is drawn outside its tabs container.
            zoom_out("yard", state_handle, Some(window), cx);
            tabs.focus.focus(window, cx);
        }
        tabs.select(nodes[adjacent].clone(), window, cx);
        true
    })
}

/// Returns the innermost shown node that contains the keyboard focus.
pub fn focused_node(window: &Window, cx: &App) -> Option<NodeId> {
    let Some(state) = state_of(window.window_handle().window_id(), cx) else {
        tracing::info!("no window");
        return None;
    };
    node_containing_focus(&state.borrow(), &window.focused(cx)?, window, cx)
}

fn node_containing_focus(
    layout_state: &WindowState,
    target: &FocusHandle,
    window: &Window,
    cx: &App,
) -> Option<NodeId> {
    let registry = cx.try_global::<Registry>()?;
    find_in_drawn(registry, layout_state, cx, |node| {
        (!is_frame_node(node)
            && layout_state
                .nodes
                .focus(node)
                .is_some_and(|focus| focus.handle.contains(target, window)))
        .then(|| node.clone())
    })
}

/// Returns the last drawn bounds of a shown node in `window`.
pub fn node_bounds(window: &Window, cx: &App, node: &str) -> Option<Bounds<Pixels>> {
    let state_handle = query_state(window, cx)?;
    let layout_state = state_handle.borrow();
    let target = layout_state.nodes.runtime_id(node)?;
    let registry = cx.try_global::<Registry>()?;
    find_in_drawn(registry, &layout_state, cx, |current| {
        (current == &target)
            .then(|| layout_state.nodes.bounds(current))
            .flatten()
    })
}

/// Takes a shown node's focus handle from its shell wrapper in `window`. Track
/// it on a component element with an ID and an accessibility role.
pub fn focus_handle(window: &Window, cx: &App, node: &str) -> Option<FocusHandle> {
    let state = query_state(window, cx)?;
    let state = state.borrow();
    let focus = shown_node_focus(&state, cx, node).or_else(|| {
        let target = state.nodes.runtime_id(node)?;
        if state.nodes.has_view(&target) {
            return None;
        }
        // The factory can claim the handle before its view enters the registry.
        state.nodes.focus(&target)
    })?;
    focus.taken.set(true);
    Some(focus.handle.clone())
}

/// Returns a shown node's focus handle in `window` for queries or programmatic
/// focus, leaving focus tracking with its current owner.
pub fn node_focus_handle(window: &Window, cx: &App, node: &str) -> Option<FocusHandle> {
    let state = query_state(window, cx)?;
    shown_node_focus(&state.borrow(), cx, node).map(|focus| focus.handle.clone())
}

fn shown_node_focus(layout_state: &WindowState, cx: &App, node: &str) -> Option<Rc<NodeFocus>> {
    let target = layout_state.nodes.runtime_id(node)?;
    if is_frame_node(&target) {
        return None;
    }
    let registry = cx.try_global::<Registry>()?;
    find_in_drawn(registry, layout_state, cx, |current| {
        (current == &target)
            .then(|| layout_state.nodes.focus(current))
            .flatten()
    })
}

fn find_in_drawn<T>(
    registry: &Registry,
    layout_state: &WindowState,
    cx: &App,
    mut visit: impl FnMut(&NodeId) -> Option<T>,
) -> Option<T> {
    let tabs_selected: BTreeMap<NodeId, Option<NodeId>> = layout_state
        .tabs
        .iter()
        .filter_map(|weak| weak.upgrade())
        .map(|tabs| {
            let tabs = tabs.read(cx);
            (tabs.node.clone(), tabs.selected.clone())
        })
        .collect();
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let tree = layers.current();
    let drawn_root = tree.root().map(|root| &root.id)?;
    let zoomed = layout_state
        .zoomed
        .as_ref()
        .filter(|node| layout_state.nodes.has_view(node));
    // A page shows in the body over the root: the root's tree is not shown.
    let covered = layout_state
        .window_id()
        .is_some_and(|window| pages::top(cx, window).is_some());
    let is_empty = |node: &NodeId| {
        !layout_state.nodes.has_view(node)
            || node_emptiness(
                registry,
                layout_state,
                tree,
                node,
                Emptiness::Remembered,
                cx,
            )
            .0
    };
    #[allow(clippy::too_many_arguments)]
    fn walk<T>(
        tree: &Tree,
        items: &ItemChildren,
        is_empty: &dyn Fn(&NodeId) -> bool,
        tabs_selected: &BTreeMap<NodeId, Option<NodeId>>,
        zoomed: Option<&NodeId>,
        covered: bool,
        current: &NodeId,
        visit: &mut impl FnMut(&NodeId) -> Option<T>,
    ) -> Option<T> {
        if hidden(tree, current) || is_empty(current) {
            return None;
        }
        if covered && current.as_str() == "body" {
            return visit(current);
        }
        let from_child = if current.as_str() == "body"
            && let Some(zoomed_node) = zoomed
        {
            walk(
                tree,
                items,
                is_empty,
                tabs_selected,
                None,
                covered,
                zoomed_node,
                visit,
            )
        } else if let Some(selected) = tabs_selected.get(current) {
            selected.as_ref().and_then(|child| {
                walk(
                    tree,
                    items,
                    is_empty,
                    tabs_selected,
                    zoomed,
                    covered,
                    child,
                    visit,
                )
            })
        } else {
            tree.slots(current).find_map(|(slot, _)| {
                slot_nodes(tree, items, current, slot.as_str())
                    .iter()
                    .find_map(|child| {
                        walk(
                            tree,
                            items,
                            is_empty,
                            tabs_selected,
                            zoomed,
                            covered,
                            child,
                            visit,
                        )
                    })
            })
        };
        from_child.or_else(|| visit(current))
    }
    walk(
        tree,
        &layout_state.item_children.borrow(),
        &is_empty,
        &tabs_selected,
        zoomed,
        covered,
        drawn_root,
        &mut visit,
    )
}

// A layout can be switched away from, or its window closed, before its
// debounce or write finishes. Keep the snapshot and queue with the path.
#[derive(Default)]
struct LayoutFiles(BTreeMap<PathBuf, LayoutFile>);

impl Global for LayoutFiles {}

struct LayoutFile {
    saves: SaveQueue,
    latest: Arc<Vec<Operation>>,
}

fn save(state_handle: &Rc<RefCell<WindowState>>, cx: &mut App) {
    use gpui::BorrowAppContext as _;

    super::session::layout_changed(cx);
    let Some((path, ops)) = cx.try_global::<Registry>().and_then(|registry| {
        let layout_state = state_handle.borrow();
        if !layout_state.default_fixed {
            return None;
        }
        let path = layout_path(registry, &layout_state)?;
        Some((path, layout_state.saved_user_layer()))
    }) else {
        return;
    };
    cx.update_default_global::<LayoutFiles, _>(|files, cx| {
        let file = files.0.entry(path).or_insert_with_key(|path| {
            let path = path.clone();
            let saves = SaveQueue::new(
                cx,
                Duration::from_millis(100),
                Some(Duration::from_secs(2)),
                OnQuit::Pending,
                move |cx, reason| capture_layout(cx, &path, reason),
            );
            LayoutFile {
                saves,
                latest: Arc::default(),
            }
        });
        file.latest = Arc::new(ops);
        file.saves.changed(cx);
    });
}

fn capture_layout(cx: &App, path: &Path, reason: SaveReason) -> Option<Write> {
    check_layout_file(cx, path);
    let ops = cx.global::<LayoutFiles>().0[path].latest.clone();
    let operations = ops.len();
    let save_group = move || tracing::info_span!("layout-save", operations);
    if skip_saved_file(cx, path, reason, save_group) {
        return None;
    }
    let path = path.to_owned();
    Some(Box::new(move || {
        let _group = save_group().entered();
        if reason.write(&path, encode(&ops).as_bytes()).is_err() {
            return false;
        }
        tracing::debug!("saved");
        true
    }))
}

fn is_shown(tree: &Tree, node: &NodeId) -> bool {
    fn find(tree: &Tree, current: &NodeId, target: &NodeId) -> bool {
        !tree.is_hidden(current)
            && (current == target
                || tree.slots(current).any(|(_, children)| {
                    children.iter().any(|child| find(tree, &child.id, target))
                }))
    }
    tree.root().is_some_and(|root| find(tree, &root.id, node))
}

fn node_of<'a>(tree: &'a Tree, id: &NodeId) -> Option<&'a Node> {
    fn find<'a>(tree: &'a Tree, node: &'a Node, id: &NodeId) -> Option<&'a Node> {
        if &node.id == id {
            return Some(node);
        }
        tree.slots(&node.id)
            .flat_map(|(_, children)| children)
            .find_map(|child| find(tree, child, id))
    }
    find(tree, tree.root()?, &template_id(id))
}

pub(super) fn component_of<'a>(tree: &'a Tree, id: &NodeId) -> Option<&'a ComponentId> {
    node_of(tree, id).map(|node| &node.component)
}

fn collect_nodes(tree: &Tree, node: &Node, out: &mut Vec<Node>) {
    out.push(node.clone());
    for (_, children) in tree.slots(&node.id) {
        for child in children {
            collect_nodes(tree, child, out);
        }
    }
}

fn placement_props(props: serde_json::Value) -> Result<Props, String> {
    if props.is_null() {
        Ok(Props::new())
    } else {
        encode_props(props)
    }
}

fn encode_props(props: impl serde::Serialize) -> Result<Props, String> {
    match serde_json::to_value(props) {
        Ok(serde_json::Value::Object(map)) => Ok(map),
        Ok(_) => Err("props must encode as a JSON object".into()),
        Err(error) => Err(format!("props cannot be encoded as JSON: {error}")),
    }
}

fn read_props<P>(node: &NodeId, component: &ComponentId, props: &Props) -> P
where
    P: serde::Serialize + serde::de::DeserializeOwned + Default,
{
    let _group = tracing::info_span!(
        "props-read",
        node = node.as_str(),
        component = component.as_str(),
    )
    .entered();
    let default = P::default();
    let default_map = match serde_json::to_value(&default) {
        Ok(serde_json::Value::Object(map)) => map,
        Ok(_) => {
            log::error!("default props of component {component} did not encode as a JSON object");
            return default;
        }
        Err(error) => {
            log::error!("default props of component {component} cannot be encoded: {error}");
            return default;
        }
    };
    let mut merged = default_map.clone();
    let mut accepted = Vec::new();
    for (key, value) in props {
        if !default_map.contains_key(key) {
            log::warn!("node {node} has an unknown prop {key}");
            continue;
        }
        let mut candidate = default_map.clone();
        candidate.insert(key.clone(), value.clone());
        match serde_json::from_value::<P>(serde_json::Value::Object(candidate)) {
            Ok(_) => {
                merged.insert(key.clone(), value.clone());
                accepted.push(key.as_str());
            }
            Err(error) => {
                log::warn!(
                    "prop {key} of node {node} cannot be read: {error}; the default is used"
                );
            }
        }
    }
    let keys = accepted.join(",");
    tracing::debug!(keys, "props read");
    serde_json::from_value::<P>(serde_json::Value::Object(merged)).unwrap_or(default)
}

enum ContainerMode<'a> {
    Keep,
    Close(&'a NodeId),
    Reset,
}

fn reconcile_containers(
    state_handle: &Rc<RefCell<WindowState>>,
    cx: &mut App,
    mode: ContainerMode<'_>,
) {
    let (splits, tabs) = {
        let mut layout_state = state_handle.borrow_mut();
        layout_state
            .splits
            .retain(|split| split.upgrade().is_some());
        layout_state.tabs.retain(|tabs| tabs.upgrade().is_some());
        (layout_state.splits.clone(), layout_state.tabs.clone())
    };
    for split in splits {
        split
            .update(cx, |split, cx| {
                if matches!(mode, ContainerMode::Reset) {
                    // Deferred props delivery restores the reset shares and sizes.
                    split.shown_nodes.clear();
                    split.shown_shares = Rc::new(RefCell::new(Vec::new()));
                    split.shown_given.clear();
                }
                split.reconcile(&state_handle.borrow(), cx, Emptiness::Remembered);
                if let Some(tree) = split.slots.tree.upgrade() {
                    let layers = tree.borrow();
                    for (node, child) in split
                        .shown_nodes
                        .iter()
                        .zip(split.shown_shares.borrow_mut().iter_mut())
                    {
                        child.collapsed = hidden(layers.current(), node);
                    }
                }
            })
            .ok(); // A previous update may have released the split.
    }
    for tabs in tabs {
        tabs.update(cx, |tabs, cx| match mode {
            ContainerMode::Keep | ContainerMode::Close(_) => {
                let closing_selected =
                    matches!(mode, ContainerMode::Close(id) if tabs.selected.as_ref() == Some(id));
                tabs.reconcile_selection(&state_handle.borrow(), cx);
                if closing_selected && let Some(node) = &tabs.selected {
                    tracing::debug!(tabs = %tabs.node, tab = %node, "tab selected");
                }
            }
            ContainerMode::Reset => tabs.choose_first(&state_handle.borrow(), cx),
        })
        .ok(); // A previous update may have released the tabs.
    }
}

fn set_hidden(
    extension: &str,
    state: &Rc<RefCell<WindowState>>,
    window: Option<&mut Window>,
    cx: &mut App,
    node: &str,
    hidden: bool,
) {
    let op = if hidden { "hide" } else { "show" };
    run_op(extension, state, window, cx, op, node, |_, node| {
        Ok(Operation::SetHidden { node, hidden })
    });
}

// Keep one delivery per applied change, but read its props only after the
// listener releases its entity. Preserve both its window and tracing parent.
fn defer_props(state: &Rc<RefCell<WindowState>>, node: &NodeId, cx: &mut App, span: tracing::Span) {
    let Some(teller) = state
        .borrow()
        .nodes
        .records
        .borrow()
        .get(node)
        .and_then(|r| r.teller.clone())
    else {
        return;
    };
    let owner = state.borrow().window_id();
    let state = Rc::downgrade(state);
    let node = node.clone();
    cx.defer(move |cx| {
        let _span = span.enter();
        if owner.is_some_and(|id| !cx.global::<Registry>().windows.contains_key(&id)) {
            return;
        }
        let _scope = owner.map(|id| quiet_owner_scope(id, cx));
        let Some(state) = state.upgrade() else {
            return;
        };
        let props = {
            let state = state.borrow();
            let nodes = state.nodes.records.borrow();
            let Some(runtime) = nodes.get(&node) else {
                return;
            };
            if !runtime
                .teller
                .as_ref()
                .is_some_and(|current| Rc::ptr_eq(current, &teller))
            {
                return;
            }
            if let Some(copy) = &runtime.copy {
                Some(copy.props.clone())
            } else {
                let tree = state.tree.borrow();
                node_of(tree.current(), &node).map(|node| node.props.clone())
            }
        };
        if let Some(props) = props {
            teller(&props, cx);
        }
    });
}

// Keep the old position across removal. After reconciliation its index is the
// next sibling's index, or the hidden node's own index (skipped as not drawn).
struct FocusAfterHide {
    source: FocusHandle,
    parent: NodeId,
    slot: SlotName,
    index: usize,
}

impl FocusAfterHide {
    fn before_close(state: &WindowState, node: &NodeId, operations: &[Operation]) -> Option<Self> {
        // If the pane goes too, include its bar in the focus check but
        // never its surviving sibling. Restore at the outer split's position.
        let Some(Operation::Remove { node: pane }) = operations.get(1) else {
            return Self::before(state, node);
        };
        let mut focus = Self::before(state, pane)?;
        let layers = state.tree.borrow();
        for op in &operations[2..] {
            if let Operation::Remove { node } = op
                && node == &focus.parent
            {
                (focus.parent, focus.slot, focus.index, _) =
                    current_location(layers.current(), node)?;
            }
        }
        Some(focus)
    }

    fn before(state: &WindowState, node: &NodeId) -> Option<Self> {
        let layers = state.tree.borrow();
        let tree = layers.current();
        let (parent, slot, index, _) = current_location(tree, node)?;
        // A zoomed descendant is drawn directly in the body, outside its ancestors.
        let source = state
            .zoomed
            .as_ref()
            .filter(|zoom| has_ancestor(tree, zoom, node.as_str()))
            .unwrap_or(node);
        let source = state.nodes.focus(source)?.handle.clone();
        Some(Self {
            source,
            parent,
            slot,
            index,
        })
    }

    fn restore(self, state: &WindowState, window: &mut Window, cx: &mut App) {
        if !self.source.contains_focused(window, cx) {
            return;
        }
        let mut drawn = BTreeSet::new();
        find_in_drawn(cx.global::<Registry>(), state, cx, |node| {
            drawn.insert(node.clone());
            None::<()>
        });
        let layers = state.tree.borrow();
        let tree = layers.current();
        let items = state.item_children.borrow();
        let target = self.neighbour(tree, &items, &drawn);
        if let Some(handle) = target
            .as_ref()
            .and_then(|node| state.nodes.focus(node).map(|focus| focus.handle.clone()))
            .or_else(|| state.root_focus_handle.clone())
        {
            tracing::debug!(
                target = target.as_ref().map_or("window", NodeId::as_str),
                "focus moved"
            );
            handle.focus(window, cx);
        }
    }

    fn neighbour(
        self,
        tree: &Tree,
        items: &ItemChildren,
        drawn: &BTreeSet<NodeId>,
    ) -> Option<NodeId> {
        fn enter(
            tree: &Tree,
            items: &ItemChildren,
            drawn: &BTreeSet<NodeId>,
            node: &NodeId,
        ) -> Option<NodeId> {
            if !drawn.contains(node) {
                return None;
            }
            match component_of(tree, node)?.as_str() {
                "yard.row" | "yard.column" => slot_nodes(tree, items, node, "children")
                    .iter()
                    .find_map(|child| enter(tree, items, drawn, child)),
                _ => Some(node.clone()),
            }
        }

        let (mut parent, mut slot, mut index) = (self.parent, self.slot, self.index);
        while !is_frame_node(&parent) {
            if drawn.contains(&parent) && component_of(tree, &parent)?.as_str() == "yard.tabs" {
                return Some(parent);
            }
            let siblings = slot_nodes(tree, items, &parent, slot.as_str());
            let (before, after) = siblings.split_at(index.min(siblings.len()));
            if let Some(target) = after
                .iter()
                .chain(before.iter().rev())
                .find_map(|node| enter(tree, items, drawn, node))
            {
                return Some(target);
            }
            (parent, slot, index, _) = current_location(tree, &parent)?;
        }
        None
    }
}

fn run_op(
    extension: &str,
    state: &Rc<RefCell<WindowState>>,
    window: Option<&mut Window>,
    cx: &mut App,
    op: &'static str,
    node: &str,
    build: impl FnOnce(String, NodeId) -> Result<Operation, String>,
) {
    let props_span = tracing::info_span!("layout-op", op, node, extension);
    let _group = props_span.enter();
    run_op_in(extension, state, window, cx, node, &props_span, build);
}

fn run_window_op(
    extension: &str,
    window: &mut Window,
    cx: &mut App,
    op: &'static str,
    node: &str,
    build: impl FnOnce(String, NodeId) -> Result<Operation, String>,
) {
    let _window_scope = window_scope(window, cx);
    let props_span = tracing::info_span!("layout-op", op, node, extension);
    let _group = props_span.enter();
    let Some(state) = query_state(window, cx) else {
        return;
    };
    run_op_in(
        extension,
        &state,
        Some(window),
        cx,
        node,
        &props_span,
        build,
    );
}

fn run_op_in(
    extension: &str,
    state: &Rc<RefCell<WindowState>>,
    window: Option<&mut Window>,
    cx: &mut App,
    node: &str,
    props_span: &tracing::Span,
    build: impl FnOnce(String, NodeId) -> Result<Operation, String>,
) {
    let node_id = match operation_id(node) {
        Ok(id) => id,
        Err(error) => {
            log::error!("invalid node ID {node:?}: {error}");
            return;
        }
    };
    let target_node = node_id.clone();
    let operation = match build(extension.to_string(), node_id) {
        Ok(operation) => operation,
        Err(message) => {
            log::error!("{message}");
            return;
        }
    };
    if matches!(&operation, Operation::Add { node, .. } if refuse_retired_id(node.id.as_str())) {
        return;
    }
    {
        let state = state.borrow();
        if let Err(error) = layout_rule(
            cx.global::<Registry>(),
            &state,
            state.tree.borrow().current(),
            extension,
            &operation,
        ) {
            error.log(&operation);
            return;
        }
    }
    let focus = match &operation {
        Operation::Remove { node } | Operation::SetHidden { node, hidden: true } => {
            FocusAfterHide::before(&state.borrow(), node)
        }
        _ => None,
    };
    let applied = {
        let tree = state.borrow().tree.clone();
        let mut tree = tree.borrow_mut();
        tree.apply(operation)
    };
    let Ok(applied) = applied else {
        return;
    };
    layout_changed(
        state,
        LayoutChange::Operation {
            node: target_node,
            applied,
            focus,
        },
        window,
        cx,
        props_span,
    );
}

fn zoom(
    extension: &str,
    state: &Rc<RefCell<WindowState>>,
    window: Option<&mut Window>,
    cx: &mut App,
    node: &str,
) {
    let _group = tracing::info_span!("zoom", node, extension).entered();
    zoom_in(state, window, cx, node);
}

fn zoom_in(
    state: &Rc<RefCell<WindowState>>,
    window: Option<&mut Window>,
    cx: &mut App,
    node: &str,
) {
    if is_copy_id(node) || live_copy(&state.borrow(), node) {
        tracing::info!("{node} is a copy of an item slot");
        return;
    }
    let id = match NodeId::parse(node) {
        Ok(id) => id,
        Err(error) => {
            log::error!("invalid node ID {node:?}: {error}");
            return;
        }
    };

    if let Some(reason) = zoom_refusal(&state.borrow(), &id) {
        tracing::info!("{reason}");
        return;
    }
    let previous = state.borrow_mut().zoomed.replace(id.clone());
    if let Some(previous) = &previous
        && *previous != id
    {
        tracing::debug!(previous = %previous, "replaced");
    }
    tracing::debug!(node, "zoomed");
    refresh_window(window, state, cx);
    if previous.as_ref() != Some(&id) {
        view_state_changed(state, cx);
    }
}

fn zoom_out(
    extension: &str,
    state: &Rc<RefCell<WindowState>>,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    let _group = tracing::info_span!("zoom-out", extension).entered();
    zoom_out_in(state, window, cx);
}

fn zoom_out_in(state: &Rc<RefCell<WindowState>>, window: Option<&mut Window>, cx: &mut App) {
    let Some(node) = state.borrow_mut().zoomed.take() else {
        tracing::debug!("nothing zoomed");
        return;
    };
    tracing::debug!(node = %node, "zoomed out");
    refresh_window(window, state, cx);
    view_state_changed(state, cx);
}

struct LayoutBefore {
    views: BTreeMap<NodeId, gpui::EntityId>,
    nodes: BTreeMap<NodeId, Node>,
}

impl LayoutBefore {
    fn capture(state: &WindowState) -> Self {
        let layers = state.tree.borrow();
        let mut nodes = Vec::new();
        if let Some(root) = layers.current().root() {
            collect_nodes(layers.current(), root, &mut nodes);
        }
        Self {
            views: state.nodes.view_ids(),
            nodes: nodes
                .into_iter()
                .map(|node| (node.id.clone(), node))
                .collect(),
        }
    }
}

enum LayoutChange {
    Operation {
        node: NodeId,
        applied: Applied,
        focus: Option<FocusAfterHide>,
    },
    Tabs {
        applied: Vec<(Applied, Option<usize>)>,
        closed: Option<NodeId>,
        focus: Option<FocusAfterHide>,
    },
    Switch {
        before: LayoutBefore,
        focused: Option<NodeId>,
    },
    Reset {
        before: LayoutBefore,
        added: BTreeSet<NodeId>,
    },
}

fn create_added(
    state_handle: &Rc<RefCell<WindowState>>,
    id: &NodeId,
    window: &mut Window,
    cx: &mut App,
) {
    let node = {
        let state = state_handle.borrow();
        let layers = state.tree.borrow();
        let tree = layers.current();
        let Some((parent, slot, _, _)) = current_location(tree, id) else {
            return;
        };
        if cx
            .global::<Registry>()
            .item_slots
            .contains_key(&(parent, slot.to_string()))
        {
            return;
        }
        node_of(tree, id).unwrap().clone()
    };
    create_node(state_handle, &node, None, ViewDepth::Node, window, cx);
}

fn retry_moved(layout_state: &WindowState, target_node: &NodeId) {
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let tree = layers.current();
    let mut moved = Vec::new();
    if let Some(node) = node_of(tree, target_node) {
        collect_nodes(tree, node, &mut moved);
    }
    let moved = moved
        .into_iter()
        .map(|node| node.id)
        .collect::<BTreeSet<_>>();
    layout_state
        .nodes
        .retry_failed(|id, _| moved.contains(&template_id(id)));
}

fn layout_changed(
    state: &Rc<RefCell<WindowState>>,
    change: LayoutChange,
    mut window: Option<&mut Window>,
    cx: &mut App,
    span: &tracing::Span,
) {
    let replacing = matches!(
        change,
        LayoutChange::Switch { .. } | LayoutChange::Reset { .. }
    );
    let zoom_cleared = {
        let mut state = state.borrow_mut();
        if replacing {
            state.nodes.retry_failed(|_, _| true);
            state.zoomed.take().is_some()
        } else if state.zoomed.as_ref().is_some_and(|node| {
            let layers = state.tree.borrow();
            !is_shown(layers.current(), node) || !is_in_body(layers.current(), node)
        }) {
            let node = state.zoomed.take().unwrap();
            tracing::debug!(node = %node, "zoom cleared");
            true
        } else {
            false
        }
    };
    let mut removed_views = Vec::new();
    let mut to_tell = Vec::new();
    let mut follow_up = |node: &NodeId, applied: &Applied, cx: &mut App| match applied {
        Applied::Added => {
            if let Some(window) = window.as_deref_mut() {
                create_added(state, node, window, cx);
            }
        }
        Applied::Removed(removed) => {
            let copies = state
                .borrow()
                .nodes
                .copies(|id| removed.contains(&template_id(id)));
            for copy in copies {
                drop_copy(state, &copy);
            }
            for id in removed {
                let dropped = {
                    let mut layout_state = state.borrow_mut();
                    // Only explicit removal discards saved state still waiting for its node.
                    layout_state.pending_states.remove(id.as_str());
                    layout_state.nodes.forget_node(id)
                };
                if let Some(view) = dropped.and_then(|runtime| runtime.view) {
                    removed_views.push(view);
                    tracing::debug!(node = %id, "view dropped");
                }
            }
        }
        Applied::Moved => retry_moved(&state.borrow(), node),
        Applied::PropsSet => to_tell.push(node.clone()),
        Applied::SetHidden(_) => {}
    };
    match &change {
        LayoutChange::Operation { node, applied, .. } => follow_up(node, applied, cx),
        LayoutChange::Tabs { applied, .. } => {
            let tree = state.borrow().tree.clone();
            let start = tree.borrow().user_layer().len() - applied.len();
            for (offset, (outcome, index)) in applied.iter().enumerate() {
                let step = start + offset;
                let (op, id) = {
                    let layers = tree.borrow();
                    let (op, id) = layout_operation(&layers.user_layer()[step]);
                    (op, id.clone())
                };
                // A single move or close already holds its layout-op group.
                let _group = (offset != 0 || matches!(outcome, Applied::Added)).then(|| {
                    tracing::info_span!("layout-op", op, node = id.as_str(), extension = "yard")
                        .entered()
                });
                tree.borrow().log_applied(step, outcome, *index);
                follow_up(&id, outcome, cx);
            }
        }
        LayoutChange::Switch { before, .. } | LayoutChange::Reset { before, .. } => {
            let (root, removed) = {
                let state = state.borrow();
                let layers = state.tree.borrow();
                let tree = layers.current();
                let removed = before
                    .views
                    .keys()
                    .filter(|id| {
                        let template = template_id(id);
                        node_of(tree, &template).is_none_or(|node| match &change {
                            LayoutChange::Reset { added, .. } => added.contains(*id),
                            _ => before.nodes.get(&template).is_none_or(|old| {
                                old.component != node.component || old.extension != node.extension
                            }),
                        })
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                let mut nodes = Vec::new();
                if let Some(root) = tree.root() {
                    collect_nodes(tree, root, &mut nodes);
                }
                to_tell = nodes
                    .into_iter()
                    .filter(|node| {
                        before.views.contains_key(&node.id)
                            && !removed.contains(&node.id)
                            && before
                                .nodes
                                .get(&node.id)
                                .is_some_and(|old| old.props != node.props)
                    })
                    .map(|node| node.id)
                    .collect();
                (tree.root().cloned(), removed)
            };
            for id in removed {
                drop_copy(state, &id);
            }
            if let Some(root) = root {
                create_view(state, &root, None, window.as_deref_mut().unwrap(), cx);
            }
        }
    }
    let items_scheduled = if replacing {
        sync_items(state, window.as_deref_mut().unwrap(), cx, false);
        false
    } else {
        schedule_items(state, cx)
    };
    let mode = match &change {
        LayoutChange::Reset { .. } => ContainerMode::Reset,
        LayoutChange::Tabs {
            closed: Some(node), ..
        } => ContainerMode::Close(node),
        _ => ContainerMode::Keep,
    };
    reconcile_containers(state, cx, mode);
    for node in to_tell {
        defer_props(state, &node, cx, span.clone());
    }
    let switching = matches!(change, LayoutChange::Switch { .. });
    match change {
        LayoutChange::Operation {
            focus: Some(focus), ..
        }
        | LayoutChange::Tabs {
            focus: Some(focus), ..
        } => {
            if let Some(window) = window.as_deref_mut() {
                focus.restore(&state.borrow(), window, cx);
            } else if let Some((handle, _)) = state.borrow().item_window.as_ref() {
                // An extension may already be updating this window. Keep its old
                // controls alive until we can check the last drawn focus path.
                let handle = *handle;
                let span = span.clone();
                cx.defer(move |cx| {
                    let _group = span.enter();
                    handle
                        .update(cx, |_, window, cx| {
                            if let Some(state) = state_of(handle.window_id(), cx) {
                                focus.restore(&state.borrow(), window, cx);
                            }
                        })
                        .ok(); // The window may already have closed.
                    drop(removed_views);
                });
            }
        }
        LayoutChange::Switch { focused, before } => {
            let window = window.as_deref_mut().unwrap();
            let focus_kept = focused.is_some_and(|node| {
                find_in_drawn(cx.global::<Registry>(), &state.borrow(), cx, |shown| {
                    (shown == &node).then_some(())
                })
                .is_some()
            });
            if !focus_kept && let Some(handle) = state.borrow().root_focus_handle.clone() {
                handle.focus(window, cx);
            }
            let after = state.borrow().nodes.view_ids();
            let kept = before
                .views
                .iter()
                .filter(|(id, entity)| after.get(*id) == Some(*entity))
                .count();
            tracing::debug!(
                kept,
                dropped = before.views.len() - kept,
                created = after.len() - kept,
                "switched"
            );
        }
        _ => {}
    }
    refresh_window(window, state, cx);
    if replacing && zoom_cleared {
        state_changed(cx);
    }
    if switching {
        super::session::layout_changed(cx);
    } else {
        save(state, cx);
    }
    if !items_scheduled {
        notify_layout(state, cx);
    }
}

fn schedule_registration_items(cx: &mut App) {
    let windows = cx
        .global::<Registry>()
        .windows
        .values()
        .filter_map(|record| record.state.upgrade())
        .flat_map(|state| {
            let state = state.borrow();
            if !state.views_created {
                return Vec::new();
            }
            state
                .item_window
                .as_ref()
                .filter(|(_, owners)| owners.upgrade().is_some())
                .map(|(window, _)| *window)
                .into_iter()
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    if windows.is_empty() {
        return;
    }
    let registration = tracing::Span::current();
    cx.defer(move |cx| {
        for window in windows {
            // Fails only when the window has gone.
            window
                .update(cx, |_, window, cx| {
                    let _window_scope = window_scope(window, cx);
                    let _registration = registration.enter();
                    let Some(state) = state_of(window.window_handle().window_id(), cx) else {
                        return;
                    };
                    sync_items(&state, window, cx, true);
                    reconcile_containers(&state, cx, ContainerMode::Keep);
                    window.refresh();
                })
                .ok();
        }
    });
}

fn retry_registered_component(cx: &App, component: &ComponentId) {
    let registry = cx.global::<Registry>();
    let states = std::iter::once(registry.default.clone())
        .chain(
            registry
                .windows
                .values()
                .filter_map(|record| record.state.upgrade()),
        )
        .collect::<Vec<_>>();
    for state in states {
        let state = state.borrow();
        let layers = state.tree.borrow();
        state.nodes.retry_failed(|id, copy| {
            copy.map(|node| &node.component)
                .or_else(|| component_of(layers.current(), id))
                == Some(component)
        });
    }
}

// An operation can run inside the item model's update. Defer the read and
// the observer notification together so observers see the resulting copies.
fn schedule_items(state: &Rc<RefCell<WindowState>>, cx: &mut App) -> bool {
    let state = state.borrow();
    if !state.views_created
        || (cx.global::<Registry>().item_slots.is_empty() && state.item_states.is_empty())
    {
        return false;
    }
    let Some((window, _)) = state
        .item_window
        .as_ref()
        .filter(|(_, subscriptions)| subscriptions.upgrade().is_some())
    else {
        return false;
    };
    let window = *window;
    let operation = tracing::Span::current();
    cx.defer(move |cx| {
        let _owner = owner_scope(window.window_id(), cx);
        let Some(state) = state_of(window.window_id(), cx) else {
            return;
        };
        let _group = operation.enter();
        if window
            .update(cx, |_, window, cx| {
                sync_items(&state, window, cx, false);
                reconcile_containers(&state, cx, ContainerMode::Keep);
                window.refresh();
            })
            .is_ok()
        {
            notify_layout(&state, cx);
        }
    });
    true
}

/// Returns the key of an existing item-slot copy in `window`.
pub fn item(window: &Window, cx: &App, node: &str) -> Option<SharedString> {
    let state_handle = query_state(window, cx)?;
    let layout_state = state_handle.borrow();
    layout_state.nodes.copy_id(node)?;
    Some(node.split_once('@')?.1.to_owned().into())
}

fn drop_copy(state: &Rc<RefCell<WindowState>>, id: &NodeId) {
    let dropped = state.borrow().nodes.forget_node(id);
    if let Some(view) = dropped.and_then(|runtime| runtime.view) {
        drop(view);
        tracing::debug!(node = %id, "view dropped");
    }
}

/// Resolves the model at the slot owner, including the owner's own models.
fn item_model(
    registry: &Registry,
    layout_state: &WindowState,
    tree: &Tree,
    owner: &NodeId,
    model: TypeId,
) -> Option<AnyEntity> {
    let mut current = owner.clone();
    loop {
        if let Some(value) = layout_state.nodes.context(&current, model) {
            return Some(value);
        }
        let Some((parent, _, _, _)) = current_location(tree, &current) else {
            break;
        };
        current = parent;
    }
    registry.window_contexts.get(&model).cloned()
}

fn sync_items(
    state_handle: &Rc<RefCell<WindowState>>,
    window: &mut Window,
    cx: &mut App,
    notify: bool,
) {
    let _window_scope = window_scope(window, cx);
    let before = state_handle.borrow().item_children.borrow().clone();
    let (root, slots) = {
        let layout_state = state_handle.borrow();
        let registry = cx.default_global::<Registry>();
        if registry.item_slots.is_empty() && layout_state.item_states.is_empty() {
            return;
        }
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let mut nodes = Vec::new();
        if let Some(root) = tree.root() {
            collect_nodes(tree, root, &mut nodes);
        }
        let slots = nodes
            .iter()
            .flat_map(|node| {
                registry
                    .item_slots
                    .iter()
                    .filter(|((owner, _), _)| owner == &node.id)
                    .map(|((_, slot), declaration)| {
                        let templates = tree
                            .slots(&node.id)
                            .find(|(name, _)| name.as_str() == slot)
                            .map(|(_, nodes)| nodes.to_vec())
                            .unwrap_or_default();
                        (
                            node.id.clone(),
                            slot.clone(),
                            declaration.clone(),
                            templates,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        (tree.root().cloned(), slots)
    };
    let template_views = {
        let layout_state = state_handle.borrow();
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let mut originals = Vec::new();
        for (_, _, _, templates) in &slots {
            for template in templates {
                collect_nodes(layers.current(), template, &mut originals);
            }
        }
        originals
            .into_iter()
            .filter(|node| layout_state.nodes.has_view(&node.id))
            .map(|node| node.id)
            .collect::<BTreeSet<_>>()
    };
    for id in template_views {
        drop_copy(state_handle, &id);
    }
    // A template moved out of an item slot becomes an ordinary view again.
    if let Some(root) = root {
        let _view = create_view(state_handle, &root, None, window, cx);
    }
    let mut desired = BTreeSet::new();
    let mut active = BTreeSet::new();
    for (owner, slot, declaration, templates) in slots {
        let model = {
            let layout_state = state_handle.borrow();
            let registry = cx.global::<Registry>();
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            item_model(
                registry,
                &layout_state,
                layers.current(),
                &owner,
                declaration.model,
            )
        };
        let address = (owner.clone(), slot.clone());
        active.insert(address.clone());
        let mut state = state_handle
            .borrow_mut()
            .item_states
            .remove(&address)
            .unwrap_or_default();
        let slot_label = format!("{owner}.{slot}");
        let subscriptions = state_handle
            .borrow()
            .item_window
            .as_ref()
            .and_then(|(_, weak)| weak.upgrade());
        if let Some(subscriptions) = subscriptions {
            let model_id = model.as_ref().map(AnyEntity::entity_id);
            let previous = subscriptions.borrow().get(&address).map(|(id, _)| *id);
            if previous != model_id {
                subscriptions.borrow_mut().remove(&address);
                if let Some(model) = &model {
                    let subscription = (declaration.observe)(model, window, cx);
                    subscriptions
                        .borrow_mut()
                        .insert(address.clone(), (model.entity_id(), subscription));
                }
            }
        }
        let raw = match model {
            Some(model) => (declaration.read)(&model, cx),
            None => {
                if state.warned.insert("missing model".into()) {
                    log::warn!("item slot {slot_label} has no {} model", declaration.name);
                }
                tracing::trace!(
                    slot = slot_label.as_str(),
                    model = declaration.name,
                    "item slot has no model"
                );
                Vec::new()
            }
        };
        let mut seen = BTreeSet::new();
        let mut keys = Vec::new();
        for key in raw {
            if NodeId::parse(&key).is_err() || !seen.insert(key.clone()) {
                if state.warned.insert(format!("key:{key}")) {
                    log::warn!("item slot {slot_label} skips invalid or repeated key {key:?}");
                }
                tracing::trace!(
                    slot = slot_label.as_str(),
                    key = key.as_str(),
                    "item slot skips invalid or repeated key"
                );
                continue;
            }
            keys.push(key);
        }
        let added = keys
            .iter()
            .filter(|key| !state.keys.contains(key))
            .map(|key| key.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let removed = state
            .keys
            .iter()
            .filter(|key| !keys.contains(key))
            .map(|key| key.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let _change = (keys != state.keys).then(|| {
            tracing::info_span!("items-changed", slot = slot_label.as_str(), added, removed)
                .entered()
        });
        let old_children = state_handle
            .borrow()
            .item_children
            .borrow()
            .get(&address)
            .cloned()
            .unwrap_or_default();
        for old in old_children {
            let key = old.as_str().split_once('@').map(|(_, key)| key);
            if key.is_some_and(|key| !keys.iter().any(|current| current.as_str() == key)) {
                drop_copy(state_handle, &old);
            }
        }
        let mut children = Vec::new();
        for key in &keys {
            let pending = templates
                .iter()
                .filter_map(|template| {
                    let id = NodeId::copy(&template.id, key).expect("validated item key");
                    desired.insert(id.clone());
                    let layout_state = state_handle.borrow();
                    let tree_handle = layout_state.tree.clone();
                    let layers = tree_handle.borrow();
                    let shown = !hidden(layers.current(), &template.id);
                    (shown || layout_state.nodes.has_copy(&id)).then(|| {
                        let mut node = template.clone();
                        node.id = id;
                        node
                    })
                })
                .collect::<Vec<_>>();
            let new = pending
                .iter()
                .any(|node| !state_handle.borrow().nodes.has_copy(&node.id));
            let _copy = new.then(|| {
                tracing::info_span!("item-copy", slot = slot_label.as_str(), key = key.as_str())
                    .entered()
            });
            for node in pending {
                let previous = state_handle
                    .borrow()
                    .nodes
                    .entry(&node.id)
                    .copy
                    .replace(node.clone());
                let _view = create_view(state_handle, &node, None, window, cx);
                let changed = previous.as_ref().is_some_and(|old| old.props != node.props);
                if changed {
                    defer_props(state_handle, &node.id, cx, tracing::Span::current());
                }
                children.push(node.id);
            }
        }
        // A pending new-item selection is consumed by the next change of
        // the items, and selects the first key that change adds.
        if keys != state.keys && state_handle.borrow_mut().item_new_pending.remove(&owner) {
            let first_added = keys
                .iter()
                .filter(|key| !state.keys.contains(key))
                .find_map(|key| {
                    children
                        .iter()
                        .find(|child| {
                            child
                                .as_str()
                                .split_once('@')
                                .is_some_and(|(_, own)| own == key.as_str())
                        })
                        .cloned()
                });
            match first_added {
                Some(copy) => select_tab(state_handle, window, cx, &owner, copy),
                None => tracing::debug!(tabs = %owner, "no new item to select"),
            }
        }
        state.keys = keys;

        let mut layout_state = state_handle.borrow_mut();
        layout_state
            .item_children
            .borrow_mut()
            .insert(address.clone(), children);
        layout_state.item_states.insert(address, state);
    }
    let stale = state_handle
        .borrow()
        .nodes
        .copies(|id| !desired.contains(id));
    for id in stale {
        drop_copy(state_handle, &id);
    }

    let mut layout_state = state_handle.borrow_mut();
    if let Some((_, weak)) = &layout_state.item_window
        && let Some(subscriptions) = weak.upgrade()
    {
        subscriptions
            .borrow_mut()
            .retain(|address, _| active.contains(address));
    }
    layout_state
        .item_states
        .retain(|address, _| active.contains(address));
    layout_state
        .item_children
        .borrow_mut()
        .retain(|address, _| active.contains(address));
    // A container that left the tree has no new item to select.
    layout_state
        .item_new_pending
        .retain(|tabs| active.contains(&(tabs.clone(), "children".to_owned())));
    drop(layout_state);
    if notify && before != *state_handle.borrow().item_children.borrow() {
        notify_layout(state_handle, cx);
    }
}

/// The model of the item tabs `tabs`, and its hooks.
fn item_tabs_model(
    layout_state: &WindowState,
    cx: &App,
    tabs: &NodeId,
) -> Option<(ItemTabsHooks, AnyEntity)> {
    let registry = cx.global::<Registry>();
    let hooks = registry.item_tabs.get(tabs)?.clone();
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    match item_model(registry, layout_state, layers.current(), tabs, hooks.model) {
        Some(model) => Some((hooks, model)),
        None => {
            log::warn!("item tabs {tabs} have no {} model", hooks.name);
            None
        }
    }
}

/// Asks the model of the item tabs `tabs` inside `span`, which lasts while
/// the click is handled, including the effects GPUI runs right after it.
fn ask_item_model(
    tabs: &NodeId,
    span: tracing::Span,
    new: bool,
    window: &mut Window,
    cx: &mut App,
    ask: impl FnOnce(&ItemTabsHooks, &AnyEntity, &mut Window, &mut App),
) {
    let _group = span.clone().entered();
    let owner = window.window_handle().window_id();
    let Some(state_handle) = state_of(owner, cx) else {
        return;
    };
    let Some((hooks, model)) = item_tabs_model(&state_handle.borrow(), cx, tabs) else {
        return;
    };
    let address = (tabs.clone(), "children".to_owned());

    let mut layout_state = state_handle.borrow_mut();
    let before = item_keys(&layout_state, &address);
    layout_state.item_group_serial += 1;
    let serial = layout_state.item_group_serial;
    layout_state.item_group = Some(ItemGroup {
        serial,
        span: span.clone(),
        model: model.entity_id(),
    });
    if new {
        // Several clicks before the items change make one pending selection.
        layout_state.item_new_pending.insert(tabs.clone());
    }
    drop(layout_state);
    ask(&hooks, &model, window, cx);
    // Runs after the effects of the click, a notify during the call included.
    cx.defer(move |cx| {
        let _owner = owner_scope(owner, cx);
        let Some(state_handle) = state_of(owner, cx) else {
            return;
        };
        let mut layout_state = state_handle.borrow_mut();
        if layout_state
            .item_group
            .as_ref()
            .is_some_and(|group| group.serial == serial)
        {
            layout_state.item_group = None;
        }
        if item_keys(&layout_state, &address) == before {
            let _group = span.entered();
            tracing::debug!("items unchanged");
        }
    });
}

fn item_keys(layout_state: &WindowState, address: &(NodeId, String)) -> Vec<SharedString> {
    layout_state
        .item_states
        .get(address)
        .map(|state| state.keys.clone())
        .unwrap_or_default()
}

fn close_item_clicked(tabs: &NodeId, node: &NodeId, window: &mut Window, cx: &mut App) {
    let Some((_, key)) = node.as_str().split_once('@') else {
        return;
    };
    let key = SharedString::from(key.to_owned());
    let _window_scope = window_scope(window, cx);
    let span = tracing::info_span!("item-close", tabs = %tabs, key = key.as_str());
    ask_item_model(tabs, span, false, window, cx, |hooks, model, window, cx| {
        (hooks.close)(model, &key, window, cx)
    });
}

fn new_item_clicked(tabs: &NodeId, window: &mut Window, cx: &mut App) {
    let _window_scope = window_scope(window, cx);
    let span = tracing::info_span!("item-new", tabs = %tabs);
    ask_item_model(tabs, span, true, window, cx, |hooks, model, window, cx| {
        (hooks.new)(model, window, cx)
    });
}

/// Follows an item model's notify, inside the group of the click being
/// handled when that click asked this model.
fn item_model_notified(model: gpui::EntityId, window: &mut Window, cx: &mut App) {
    let _window_scope = window_scope(window, cx);
    let Some(state) = state_of(window.window_handle().window_id(), cx) else {
        return;
    };
    let span = state
        .borrow()
        .item_group
        .as_ref()
        .filter(|group| group.model == model)
        .map(|group| group.span.clone());
    let _group = span.map(tracing::Span::entered);
    sync_items(&state, window, cx, true);
    reconcile_containers(&state, cx, ContainerMode::Keep);
    window.refresh();
}

fn select_tab(
    state: &Rc<RefCell<WindowState>>,
    window: &mut Window,
    cx: &mut App,
    tabs: &NodeId,
    node: NodeId,
) {
    let containers = state.borrow().tabs.clone();
    let entity = containers
        .iter()
        .filter_map(WeakEntity::upgrade)
        .find(|entity| entity.read(cx).node == *tabs);
    if let Some(entity) = entity {
        entity.update(cx, |tabs, cx| {
            tabs.select(node, window, cx);
        });
    }
}

fn model_name<M: 'static>() -> &'static str {
    type_name::<M>().rsplit("::").next().unwrap()
}

/// Returns the nearest ancestor's model in `window`, falling back to the window's.
pub fn context<M: 'static>(window: &Window, cx: &App, node: &str) -> Option<Entity<M>> {
    let state_handle = query_state(window, cx)?;
    let model = model_name::<M>();
    let mut from = String::from("none");
    let result = (|| {
        let layout_state = state_handle.borrow();
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let mut current = template_id(&layout_state.nodes.runtime_id(node)?);
        node_of(tree, &current)?;
        while let Some((parent, _, _, _)) = current_location(tree, &current) {
            if let Some(value) = layout_state.nodes.context(&parent, TypeId::of::<M>()) {
                from = parent.to_string();
                return value.downcast::<M>().ok();
            }
            current = parent;
        }
        let value = cx
            .global::<Registry>()
            .window_contexts
            .get(&TypeId::of::<M>())?;
        from = String::from("window");
        value.clone().downcast::<M>().ok()
    })();
    tracing::trace!(node, model, from = from.as_str(), "context");
    result
}

fn context_rule_error(
    registry: &Registry,
    tree: &Tree,
    node: &NodeId,
    adding: Option<&ComponentId>,
    parent: &NodeId,
) -> Option<RuleError> {
    let component = match adding {
        // Let the tree report duplicate ids.
        Some(_) if node_of(tree, node).is_some() => return None,
        Some(component) => component,
        None => component_of(tree, node)?,
    };
    // Invalid targets and cycles are refused by the existing tree rules.
    node_of(tree, parent)?;
    let mut available: BTreeSet<TypeId> = registry.window_contexts.keys().copied().collect();
    let mut current = parent.clone();
    loop {
        if &current == node {
            return None;
        }
        if let Some(providers) =
            component_of(tree, &current).and_then(|id| registry.providers.get(id))
        {
            available.extend(providers.iter().map(|provider| provider.model));
        }
        let Some((ancestor, _, _, _)) = current_location(tree, &current) else {
            break;
        };
        current = ancestor;
    }
    fn missing(
        registry: &Registry,
        tree: &Tree,
        node: &NodeId,
        component: &ComponentId,
        available: &BTreeSet<TypeId>,
        parent: &NodeId,
    ) -> Option<RuleError> {
        if let Some(requirements) = registry.requirements.get(component) {
            for (model, name) in requirements {
                if !available.contains(model) {
                    return Some(RuleError::Context(node.clone(), name, parent.clone()));
                }
            }
        }
        let mut available = available.clone();
        if let Some(providers) = registry.providers.get(component) {
            available.extend(providers.iter().map(|provider| provider.model));
        }
        tree.slots(node)
            .flat_map(|(_, children)| children)
            .find_map(|child| {
                missing(
                    registry,
                    tree,
                    &child.id,
                    &child.component,
                    &available,
                    parent,
                )
            })
    }
    missing(registry, tree, node, component, &available, parent)
}

fn slot_count_rule_error(
    registry: &Registry,
    tree: &Tree,
    parent: &NodeId,
    slot: &SlotName,
    moving: Option<&NodeId>,
) -> Option<RuleError> {
    let component = component_of(tree, parent)?;
    if !registry
        .slots_for_one
        .contains(&(component.clone(), slot.clone()))
    {
        return None;
    }
    let held = tree
        .slots(parent)
        .find(|(name, _)| *name == slot)?
        .1
        .first()?;
    if moving == Some(&held.id) {
        return None;
    }
    Some(RuleError::Full(
        parent.clone(),
        slot.clone(),
        held.id.clone(),
    ))
}

fn is_copy_id(value: &str) -> bool {
    value.split_once('@').is_some_and(|(template, key)| {
        NodeId::parse(template).is_ok() && NodeId::parse(key).is_ok()
    })
}

fn live_copy(layout_state: &WindowState, value: &str) -> bool {
    layout_state.nodes.copy_id(value).is_some()
}

fn operation_copy(operation: &Operation) -> Option<&NodeId> {
    fn at_copy(at: &Position) -> Option<&NodeId> {
        match at {
            Position::Before(node) | Position::After(node) if is_copy_id(node.as_str()) => {
                Some(node)
            }
            _ => None,
        }
    }
    match operation {
        Operation::Add {
            node, parent, at, ..
        } => {
            if is_copy_id(node.id.as_str()) {
                Some(&node.id)
            } else if is_copy_id(parent.as_str()) {
                Some(parent)
            } else {
                at_copy(at)
            }
        }
        Operation::Move {
            node, parent, at, ..
        } => {
            if is_copy_id(node.as_str()) {
                Some(node)
            } else if is_copy_id(parent.as_str()) {
                Some(parent)
            } else {
                at_copy(at)
            }
        }
        Operation::Remove { node }
        | Operation::SetHidden { node, .. }
        | Operation::SetProps { node, .. } => is_copy_id(node.as_str()).then_some(node),
    }
}

fn operation_id(value: &str) -> Result<NodeId, yard_layout::IdError> {
    if let Some((template, key)) = value.split_once('@') {
        NodeId::copy(&NodeId::parse(template)?, key)
    } else {
        NodeId::parse(value)
    }
}

enum RuleError {
    Copy(NodeId),
    Bar,
    Full(NodeId, SlotName, NodeId),
    Namespace,
    Frame,
    Unregistered,
    Undeclared(ComponentId),
    Context(NodeId, &'static str, NodeId),
    Root(&'static str),
    Required(NodeId, &'static str, NodeId),
}

impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Copy(node) => write!(f, "{node} is a copy of an item slot"),
            Self::Bar => f.write_str("the bars take only items"),
            Self::Full(parent, slot, held) => write!(
                f,
                "{parent}.{slot} holds one node, and already holds {held}"
            ),
            Self::Namespace => f.write_str("component is not in the extension's namespace"),
            Self::Frame => f.write_str("the window's frame belongs to the shell"),
            Self::Unregistered => f.write_str("component is not registered"),
            Self::Undeclared(_) => f.write_str("parent component does not declare slot"),
            Self::Context(node, name, parent) => write!(
                f,
                "{node} requires a {name} model, and none is above {parent}"
            ),
            Self::Root(verb) => write!(f, "the root cannot be {verb}"),
            Self::Required(node, verb, required) if node == required => {
                write!(f, "{node} cannot be {verb}: it is required")
            }
            Self::Required(node, verb, required) => write!(
                f,
                "{node} cannot be {verb}: it holds the required node {required}"
            ),
        }
    }
}

impl RuleError {
    fn log(&self, operation: &Operation) {
        let (_, id) = layout_operation(operation);
        match (self, operation) {
            (
                Self::Bar,
                Operation::Add { parent, slot, .. } | Operation::Move { parent, slot, .. },
            ) => tracing::info!(parent = %parent, slot = %slot, "{self}"),
            (Self::Namespace, Operation::Add { node, .. }) => {
                tracing::info!(node = %id, component = %node.component, extension = %node.extension, "{self}")
            }
            (Self::Unregistered, Operation::Add { node, .. }) => {
                tracing::info!(node = %id, component = %node.component, "{self}")
            }
            (
                Self::Undeclared(component),
                Operation::Add { parent, slot, .. } | Operation::Move { parent, slot, .. },
            ) => {
                tracing::info!(node = %id, parent = %parent, parent_component = %component, slot = %slot, "{self}")
            }
            (
                Self::Frame,
                Operation::Add {
                    node, parent, slot, ..
                },
            ) => {
                tracing::info!(node = %id, component = %node.component, parent = %parent, slot = %slot, "{self}")
            }
            (
                Self::Frame | Self::Root(_),
                Operation::Move {
                    parent, slot, at, ..
                },
            ) => {
                tracing::info!(node = %id, parent = %parent, slot = %slot, index = %index_field(at), "{self}")
            }
            (Self::Frame | Self::Root(_), _) => tracing::info!(node = %id, "{self}"),
            _ => tracing::info!("{self}"),
        }
    }
}

fn layout_rule(
    registry: &Registry,
    state: &WindowState,
    tree: &Tree,
    actor: &str,
    operation: &Operation,
) -> Result<(), RuleError> {
    if let Some(node) = operation_copy(operation) {
        return Err(RuleError::Copy(node.clone()));
    }
    let (_, id) = layout_operation(operation);
    let root = state.extension_root.as_ref() == Some(id);
    let (parent, slot, adding) = match operation {
        Operation::Add {
            node, parent, slot, ..
        } => (parent, slot, Some(&node.component)),
        Operation::Move { parent, slot, .. } => (parent, slot, None),
        _ => {
            if is_frame_node(id) {
                return Err(RuleError::Frame);
            }
            if root {
                match operation {
                    Operation::Remove { .. } => return Err(RuleError::Root("removed")),
                    Operation::SetHidden { .. } => return Err(RuleError::Root("hidden or shown")),
                    _ => {}
                }
            }
            return required_rule_error(registry, state, tree, operation).map_or(Ok(()), Err);
        }
    };
    if is_bar(parent) {
        return Err(RuleError::Bar);
    }
    let moving = adding.is_none().then_some(id);
    if let Some(error) = slot_count_rule_error(registry, tree, parent, slot, moving) {
        return Err(error);
    }
    if let Some(component) = adding {
        let namespace = component.as_str().split('.').next();
        if namespace != Some(actor) && namespace != Some("yard") {
            return Err(RuleError::Namespace);
        }
        if is_frame_component(component) || is_frame_slot(parent, slot) {
            return Err(RuleError::Frame);
        }
        if !registry.components.contains_key(component) {
            return Err(RuleError::Unregistered);
        }
    } else {
        if is_frame_node(id) || is_frame_slot(parent, slot) {
            return Err(RuleError::Frame);
        }
        if root {
            return Err(RuleError::Root("moved"));
        }
    }
    if let Some(component) = component_of(tree, parent)
        && !registry
            .components
            .get(component)
            .is_some_and(|component| component.slots.contains(slot))
    {
        return Err(RuleError::Undeclared(component.clone()));
    }
    context_rule_error(registry, tree, id, adding, parent).map_or(Ok(()), Err)
}

/// Why a `hide` or `remove` would take a node of a required component off
/// screen, if it would. The default layout is not checked.
fn required_rule_error(
    registry: &Registry,
    layout_state: &WindowState,
    tree: &Tree,
    operation: &Operation,
) -> Option<RuleError> {
    let (node, verb) = match operation {
        Operation::Remove { node } => (node, "removed"),
        Operation::SetHidden { node, hidden: true } => (node, "hidden"),
        _ => return None,
    };
    if !layout_state.default_fixed || registry.required.is_empty() {
        return None;
    }
    fn first_required<'a>(registry: &Registry, tree: &'a Tree, node: &'a Node) -> Option<&'a Node> {
        if registry.required.contains(&node.component) {
            return Some(node);
        }
        tree.slots(&node.id)
            .flat_map(|(_, children)| children)
            .find_map(|child| first_required(registry, tree, child))
    }
    let required = first_required(registry, tree, node_of(tree, node)?)?;
    Some(RuleError::Required(node.clone(), verb, required.id.clone()))
}

#[derive(Default)]
struct UrlRouting {
    scheme: String,
    handlers: BTreeMap<String, UrlHandler>,
    pending: VecDeque<Vec<String>>,
    extensions_loaded: bool,
    dispatching: bool,
}

/// Sets the product's URL scheme.
pub fn set_url_scheme(cx: &mut App, scheme: &str) {
    cx.default_global::<Registry>().urls.scheme = scheme.to_owned();
}

/// Queues URLs received from the platform and dispatches them when ready.
pub fn open_urls(cx: &mut App, urls: Vec<String>) {
    if !cx.default_global::<Registry>().urls.extensions_loaded {
        let _group = tracing::info_span!("urls-open", count = urls.len()).entered();
        for url in &urls {
            let _group = url_span(cx, url_parts(url)).entered();
            tracing::debug!("kept until extensions load");
        }
    }
    cx.global_mut::<Registry>().urls.pending.push_back(urls);
    drain_urls(cx);
}

/// Hands over URLs that arrived before extension loading finished.
pub fn extensions_loaded(cx: &mut App) {
    let routing = &mut cx.default_global::<Registry>().urls;
    if routing.extensions_loaded {
        return;
    }
    routing.extensions_loaded = true;
    let count: usize = routing.pending.iter().map(Vec::len).sum();
    if !routing.pending.is_empty() {
        let _group = tracing::info_span!("urls-handover").entered();
        tracing::debug!(count, "handed over");
        drain_urls(cx);
    }
    hand_over_files(cx);
}

fn drain_urls(cx: &mut App) {
    let routing = &mut cx.global_mut::<Registry>().urls;
    if !routing.extensions_loaded || routing.dispatching {
        return;
    }
    // Calls from a handler append to the queue. The outer drain finishes
    // this batch and any older queued batches before it reaches those URLs.
    routing.dispatching = true;
    while let Some(batch) = cx.global_mut::<Registry>().urls.pending.pop_front() {
        let _group = tracing::info_span!("urls-open", count = batch.len()).entered();
        for url in batch {
            dispatch_url(cx, &url);
        }
    }
    cx.global_mut::<Registry>().urls.dispatching = false;
}

fn dispatch_url(cx: &mut App, url: &str) {
    let parts = url_parts(url);
    let _group = url_span(cx, parts).entered();
    match url_handler(cx, parts) {
        Ok(handler) => {
            handler(url, cx);
            tracing::debug!("handled");
        }
        Err(reason) => tracing::info!(%reason, "refused"),
    }
}

fn url_handler(cx: &App, parts: Option<(&str, &str)>) -> Result<UrlHandler, String> {
    let (scheme, host) = parts.ok_or("invalid URL")?;
    let registry = cx.global::<Registry>();
    if !scheme.eq_ignore_ascii_case(&registry.urls.scheme) {
        return Err("wrong scheme".into());
    }
    if host.is_empty() {
        return Err("no host".into());
    }
    let name = host.to_ascii_lowercase();
    if !registry.extensions.contains_key(&name) {
        // A host that names no extension may be anything, a secret too.
        return Err("no such extension".into());
    }
    registry
        .urls
        .handlers
        .get(&name)
        .cloned()
        .ok_or_else(|| format!("no handler for extension {host}"))
}

/// The group of one URL. It names the host only when the host names a
/// registered extension, since any other host may be anything, a secret too.
fn url_span(cx: &App, parts: Option<(&str, &str)>) -> tracing::Span {
    let (scheme, host) = parts.unwrap_or_default();
    let known = cx
        .try_global::<Registry>()
        .is_some_and(|registry| registry.extensions.contains_key(&host.to_ascii_lowercase()));
    if known {
        tracing::info_span!("url-open", scheme, host)
    } else {
        tracing::info_span!("url-open", scheme)
    }
}

fn url_parts(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once(':')?;
    let mut scheme_bytes = scheme.bytes();
    if !scheme_bytes.next()?.is_ascii_alphabetic()
        || !scheme_bytes.all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
        || url.chars().any(|character| {
            character.is_whitespace() || character.is_control() || "<>\"{}|\\^`".contains(character)
        })
        || url.bytes().enumerate().any(|(index, byte)| {
            byte == b'%'
                && !url
                    .as_bytes()
                    .get(index + 1..index + 3)
                    .is_some_and(|escape| escape.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return None;
    }
    let Some(rest) = rest.strip_prefix("//") else {
        return Some((scheme, ""));
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = match authority.split_once('@') {
        Some((user, host_port)) if user.bytes().all(|byte| name_byte(byte) || byte == b':') => {
            host_port
        }
        Some(_) => return None,
        None => authority,
    };
    let (host, port) = if let Some(literal) = host_port.strip_prefix('[') {
        let (address, suffix) = literal.split_once(']')?;
        address.parse::<std::net::Ipv6Addr>().ok()?;
        let port = if suffix.is_empty() {
            ""
        } else {
            suffix.strip_prefix(':')?
        };
        (&host_port[..address.len() + 2], port)
    } else {
        let (host, port) = host_port.split_once(':').unwrap_or((host_port, ""));
        if !host.bytes().all(name_byte) {
            return None;
        }
        (host, port)
    };
    if !port.bytes().all(|byte| byte.is_ascii_digit())
        || (!port.is_empty() && port.parse::<u16>().is_err())
    {
        return None;
    }
    Some((scheme, host))
}

fn name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=%".contains(&byte)
}

#[derive(Default)]
struct FileRouting {
    owners: BTreeMap<String, String>,
    handlers: BTreeMap<String, FileHandler>,
    pending: VecDeque<Vec<PathBuf>>,
    ready: bool,
    dispatching: bool,
}

/// Queues a batch of absolute paths and dispatches it once startup is ready.
pub fn open_files(cx: &mut App, paths: Vec<PathBuf>) {
    let registry = cx.default_global::<Registry>();
    if !registry.files.ready || !registry.urls.extensions_loaded {
        let _group = tracing::info_span!("files-open", count = paths.len()).entered();
        registry.files.pending.push_back(paths);
        tracing::debug!("kept until startup is ready");
        return;
    }
    registry.files.pending.push_back(paths);
    drain_files(cx, false);
}

/// Signals that startup has opened its first window.
pub fn files_ready(cx: &mut App) {
    let files = &mut cx.default_global::<Registry>().files;
    if files.ready {
        return;
    }
    files.ready = true;
    hand_over_files(cx);
}

/// Save permissions are kept by path for the life of this app.
#[derive(Default)]
pub(super) struct SavedFiles {
    permissions: RefCell<BTreeMap<PathBuf, SavePermission>>,
    pub(super) pending_window_bounds: RefCell<BTreeMap<PathBuf, gpui::WindowBounds>>,
    startup_notice: RefCell<StartupNotice>,
}

impl Global for SavedFiles {}

#[derive(Default)]
enum StartupNotice {
    #[default]
    Collecting,
    Required,
    Queued(PathBuf),
    Clear,
    Delivered,
}

enum SavePermission {
    Writable,
    Protected { skip_logged: bool },
}

pub(super) fn record_saved_file<T>(cx: &App, path: &Path, loaded: &Loaded<T>) {
    let Some(files) = cx.try_global::<SavedFiles>() else {
        return;
    };
    let mut permissions = files.permissions.borrow_mut();
    let permission = permissions
        .entry(path.to_path_buf())
        .or_insert(SavePermission::Writable);
    if !loaded.writable && matches!(permission, SavePermission::Writable) {
        *permission = SavePermission::Protected { skip_logged: false };
    }
    if matches!(
        loaded.status,
        LoadStatus::Newer { .. } | LoadStatus::MigrationFailed { .. } | LoadStatus::Unreadable
    ) {
        let mut notice = files.startup_notice.borrow_mut();
        if matches!(*notice, StartupNotice::Collecting) {
            *notice = StartupNotice::Required;
        }
    }
}

pub(super) fn saved_file_checked(cx: &App, path: &Path) -> bool {
    cx.try_global::<SavedFiles>()
        .is_some_and(|files| files.permissions.borrow().contains_key(path))
}

/// Skips a protected write and logs the first attempt in the saver's span.
pub(super) fn skip_saved_file(
    cx: &App,
    path: &Path,
    reason: crate::save_queue::SaveReason,
    save_group: impl FnOnce() -> tracing::Span,
) -> bool {
    let Some(files) = cx.try_global::<SavedFiles>() else {
        return false;
    };
    let mut permissions = files.permissions.borrow_mut();
    let Some(SavePermission::Protected { skip_logged }) = permissions.get_mut(path) else {
        return false;
    };
    let first = !std::mem::replace(skip_logged, true);
    drop(permissions);
    if first {
        let _group = save_group().entered();
        if reason == crate::save_queue::SaveReason::Drain {
            tracing::info!("save skipped");
        } else {
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            tracing::info!(%file, "save skipped");
        }
    }
    true
}

/// Finishes collecting startup notices and posts the warning to the first usable window.
pub fn show_saved_files_warning(
    cx: &mut App,
    windows: &[gpui::AnyWindowHandle],
    data_dir: PathBuf,
) {
    let Some(files) = cx.try_global::<SavedFiles>() else {
        return;
    };
    {
        let mut notice = files.startup_notice.borrow_mut();
        match *notice {
            StartupNotice::Collecting => {
                *notice = StartupNotice::Clear;
                return;
            }
            StartupNotice::Required => *notice = StartupNotice::Queued(data_dir),
            StartupNotice::Queued(_) => {}
            StartupNotice::Clear | StartupNotice::Delivered => return,
        }
    }
    try_saved_files_warning(cx, windows);
}

/// Shares the startup warning even when the database first opens after startup.
pub fn data_file_unusable(cx: &mut App, data_dir: PathBuf) {
    {
        let files = cx.default_global::<SavedFiles>();
        let mut notice = files.startup_notice.borrow_mut();
        match *notice {
            StartupNotice::Collecting => {
                *notice = StartupNotice::Required;
                return;
            }
            StartupNotice::Clear => *notice = StartupNotice::Queued(data_dir),
            StartupNotice::Required | StartupNotice::Queued(_) | StartupNotice::Delivered => return,
        }
    }
    let active = cx.active_window();
    try_saved_files_warning(cx, active.as_slice());
}

fn try_saved_files_warning(cx: &mut App, windows: &[gpui::AnyWindowHandle]) {
    let other_windows = cx
        .windows()
        .into_iter()
        .filter(|window| !windows.contains(window));
    for window in windows.iter().copied().chain(other_windows) {
        if post_saved_files_warning(cx, window) {
            break;
        }
    }
}

fn post_saved_files_warning(cx: &mut App, window: gpui::AnyWindowHandle) -> bool {
    let Some(files) = cx.try_global::<SavedFiles>() else {
        return false;
    };
    let data_dir = match &*files.startup_notice.borrow() {
        StartupNotice::Queued(data_dir) => data_dir.clone(),
        _ => return false,
    };
    let posted = window.update(cx, |_, window, cx| {
        let Some(layer) = toast_layer(window, cx) else {
            return false;
        };
        let extension = Extension::shell();
        let toast = yard_ui::Toast::localized(yard_ui::ToastKind::Warning, |cx| {
            yard_i18n::t(cx, "yard_shell.saved_files_warning")
        })
        .localized_action(
            |cx| yard_i18n::t(cx, "yard_shell.show_data_folder"),
            move |_, cx| {
                // reveal_path logs its refusal in its own group.
                extension.reveal_path(&data_dir, cx).ok();
            },
        );
        layer.update(cx, |layer, cx| layer.show_toast(toast, cx));
        cx.global::<SavedFiles>()
            .startup_notice
            .replace(StartupNotice::Delivered);
        true
    });
    posted.unwrap_or(false)
}

fn hand_over_files(cx: &mut App) {
    let registry = cx.global::<Registry>();
    if !registry.files.ready || !registry.urls.extensions_loaded {
        return;
    }
    crate::documents::recover_drafts(cx);
    if !cx.global::<Registry>().files.pending.is_empty() {
        drain_files(cx, true);
    }
}

fn drain_files(cx: &mut App, hand_over: bool) {
    let files = &mut cx.global_mut::<Registry>().files;
    if files.dispatching {
        return;
    }
    // Calls from a handler queue the next batch behind those already waiting.
    files.dispatching = true;
    if hand_over {
        let kept = std::mem::take(&mut files.pending);
        let count: usize = kept.iter().map(Vec::len).sum();
        let _group = tracing::info_span!("files-ready", count).entered();
        tracing::debug!("handing over");
        for batch in kept {
            dispatch_files(cx, batch);
        }
    }
    while let Some(batch) = cx.global_mut::<Registry>().files.pending.pop_front() {
        let _group = tracing::info_span!("files-open", count = batch.len()).entered();
        dispatch_files(cx, batch);
    }
    cx.global_mut::<Registry>().files.dispatching = false;
}

fn dispatch_files(cx: &mut App, batch: Vec<PathBuf>) {
    let mut deliveries = BTreeMap::<String, Vec<PathBuf>>::new();
    for path in batch {
        let Some(extension) = path.extension().filter(|ext| !ext.is_empty()) else {
            let _group = tracing::info_span!("file-open").entered();
            tracing::info!(reason = "no extension", "refused");
            continue;
        };
        let claim = file_claim(cx, extension);
        let Some((extension, owner)) = claim else {
            let _group = tracing::info_span!("file-open").entered();
            tracing::info!(reason = "no handler", "refused");
            continue;
        };
        let _group = tracing::info_span!("file-open", extension = extension.as_str()).entered();
        deliveries.entry(owner.clone()).or_default().push(path);
        tracing::debug!("routed");
    }
    for (owner, paths) in deliveries {
        let _group = tracing::info_span!(
            "files-deliver",
            handler = owner.as_str(),
            count = paths.len()
        )
        .entered();
        if let Some(handler) = document_file_handler(cx, &owner, &paths[0]) {
            handler(&paths, cx);
            tracing::debug!("delivered");
        }
    }
}

fn file_claim<'a>(cx: &'a App, extension: &std::ffi::OsStr) -> Option<(&'a String, &'a String)> {
    let owners = &cx.try_global::<Registry>()?.files.owners;
    owners.get_key_value(&extension.to_str()?.to_lowercase())
}

pub(crate) fn document_file_handler(cx: &App, owner: &str, path: &Path) -> Option<FileHandler> {
    let registry = cx.try_global::<Registry>()?;
    let (_, claimed_owner) = file_claim(cx, path.extension()?)?;
    if claimed_owner != owner || !registry.extensions.contains_key(owner) {
        return None;
    }
    registry.files.handlers.get(owner).cloned()
}

/// The application-assigned namespace for an extension's contributions.
#[derive(Clone)]
pub struct Extension {
    pub(crate) name: String,
    color_owner: Option<Arc<yard_ui::ColorOwner>>,
}

impl Extension {
    pub(crate) fn shell() -> Self {
        Self {
            name: "yard".into(),
            color_owner: None,
        }
    }

    /// Registers a compiled-in theme during initialization.
    pub fn register_theme(&self, cx: &mut App, asset: yard_ui::ThemeAsset) {
        let registry = cx.global::<Registry>();
        if let Some(&order) = registry.extensions.get(&self.name) {
            yard_ui::register_theme_asset(cx, &self.name, order, asset);
        }
    }

    /// Registers colors in this extension's namespace during initialization.
    pub fn register_colors(&self, cx: &mut App, definitions: &[yard_ui::ColorDefinition]) {
        if let Some(owner) = &self.color_owner {
            yard_ui::register_colors(cx, owner, definitions);
        }
    }

    /// Runs the startup callback with this extension's icon namespace open.
    #[doc(hidden)]
    pub fn run_init(&self, cx: &mut App, init: impl FnOnce(&mut App, &Extension)) {
        if let Some(owner) = &self.color_owner {
            owner.with_icon_init(cx, |cx| init(cx, self));
        } else {
            init(cx, self);
        }
    }

    /// Registers an embedded icon in this extension's namespace during initialization.
    pub fn register_icon(
        &self,
        cx: &mut App,
        name: &str,
        svg: &'static [u8],
    ) -> Result<yard_ui::IconId, yard_ui::IconError> {
        yard_ui::register_owned_icon(cx, &self.name, self.color_owner.as_deref(), name, svg)
    }

    /// Registers a product icon theme during initialization.
    pub fn register_product_icon_theme(&self, cx: &mut App, theme: yard_ui::ProductIconTheme) {
        yard_ui::register_owned_product_icon_theme(
            cx,
            &self.name,
            self.color_owner.as_deref(),
            theme,
        );
    }

    /// Keeps the app alive without windows until this extension clears its request.
    pub fn set_keep_alive(&self, keep_alive: bool, cx: &mut App) {
        let extension = self.name.as_str();
        let _group = tracing::info_span!("keep-alive-set", extension, keep_alive).entered();
        let requests = &mut cx.default_global::<Registry>().keep_alive;
        let changed = if keep_alive {
            requests.insert(self.name.clone())
        } else {
            requests.remove(extension)
        };
        if changed {
            tracing::debug!("changed");
        } else {
            tracing::trace!("unchanged");
        }
    }

    /// Claims file extensions case-insensitively, without their leading dots.
    pub fn on_open_files(
        &self,
        cx: &mut App,
        extensions: &[&str],
        handler: impl Fn(&[PathBuf], &mut App) + 'static,
    ) {
        let _group =
            tracing::info_span!("file-handler-register", extension = self.name.as_str()).entered();
        let files = &mut cx.default_global::<Registry>().files;
        let Entry::Vacant(entry) = files.handlers.entry(self.name.clone()) else {
            log::error!("extension {} already has a file handler", self.name);
            return;
        };
        entry.insert(Rc::new(handler));
        let mut claimed = 0;
        for &extension in extensions {
            if extension.is_empty() || extension.starts_with('.') {
                log::error!("a file extension claim must be non-empty and have no leading dot");
                continue;
            }
            match files.owners.entry(extension.to_lowercase()) {
                Entry::Vacant(entry) => {
                    entry.insert(self.name.clone());
                    claimed += 1;
                }
                Entry::Occupied(entry) => {
                    log::error!("file extension {} is already claimed", entry.key());
                }
            }
        }
        tracing::debug!(claimed, "registered");
    }

    /// Registers the handler for URLs that name this extension.
    pub fn on_open_url(&self, cx: &mut App, handler: impl Fn(&str, &mut App) + 'static) {
        let _group =
            tracing::info_span!("url-handler-register", extension = self.name.as_str()).entered();
        let handlers = &mut cx.default_global::<Registry>().urls.handlers;
        match handlers.entry(self.name.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(Rc::new(handler));
                tracing::debug!("registered");
            }
            Entry::Occupied(entry) => {
                log::error!("extension {} already has a URL handler", entry.key());
            }
        }
    }

    /// Creates an extension handle. Called only by the startup.
    pub fn new(cx: &mut App, name: &str) -> Option<Extension> {
        Self::new_for_startup(cx, name, true)
    }

    /// Creates a handle, reserving its color namespace during startup even if disabled.
    pub fn new_for_startup(cx: &mut App, name: &str, enabled: bool) -> Option<Extension> {
        #[cfg(feature = "test-support")]
        if cx.is_test() {
            cx.default_global::<crate::external_open::ExternalOpenCalls>();
        }
        if name == "yard" {
            log::error!("yard is the shell's own namespace");
            return None;
        }
        if matches!(name, "extensions" | "network") {
            log::error!("{name} is reserved for the application settings");
            return None;
        }
        // An extension name follows the same slug rule as a node ID.
        if let Err(error) = NodeId::parse(name) {
            log::error!("invalid extension name {name:?}: {error}");
            return None;
        }
        if cx
            .default_global::<Registry>()
            .extensions
            .contains_key(name)
        {
            log::error!("extension {name} is already initialized");
            return None;
        }
        let color_owner = match yard_ui::color_namespace_status(cx, name) {
            yard_ui::ColorNamespaceStatus::Available => {
                Some(Arc::new(yard_ui::claim_color_namespace(cx, name)?))
            }
            yard_ui::ColorNamespaceStatus::Claimed => {
                log::error!("extension {name} already has a claimed color namespace");
                return None;
            }
            yard_ui::ColorNamespaceStatus::Closed => None,
        };
        let registry = cx.global_mut::<Registry>();
        if enabled {
            registry
                .extensions
                .insert(name.into(), registry.extensions.len());
        }
        crate::editable_settings::describe_extension(cx, name);
        Some(Self {
            name: name.into(),
            color_owner,
        })
    }

    pub(crate) fn context_menu_owner_enabled(&self, cx: &App, owner: &str) -> bool {
        cx.global::<Registry>().extensions.contains_key(owner)
    }

    pub(crate) fn context_menu_enabled(&self, cx: &App) -> bool {
        cx.global::<Registry>().extensions.contains_key(&self.name)
    }

    pub(crate) fn registration_order(&self, cx: &App) -> usize {
        cx.global::<Registry>().extensions[&self.name]
    }

    /// Reads a value from this extension's store.
    pub fn stored(&self, cx: &mut App, key: &str) -> Option<serde_json::Value> {
        tracing::trace!(key, "stored");
        if !valid_store_key(key) {
            return None;
        }
        extension_store(cx, &self.name).values.get(key).cloned()
    }

    /// Sets a value in this extension's store and schedules a save.
    pub fn store(&self, cx: &mut App, key: &str, value: serde_json::Value) {
        tracing::trace!(key, "store");
        if !valid_store_key(key) {
            return;
        }
        let values = &mut extension_store(cx, &self.name).values;
        if values.get(key) == Some(&value) {
            return;
        }
        values.insert(key.into(), value);
        store_changed(cx, &self.name);
    }

    /// Removes a value from this extension's store if it exists.
    pub fn unstore(&self, cx: &mut App, key: &str) {
        tracing::trace!(key, "unstore");
        if valid_store_key(key) && extension_store(cx, &self.name).values.remove(key).is_some() {
            store_changed(cx, &self.name);
        }
    }

    /// Registers operations to apply over the startup default when shown.
    pub fn named_layout(&self, cx: &mut App, name: &str, build: impl FnOnce(&mut NamedLayout)) {
        // Validate before running extension code, and keep refusals in their group.
        let refusal = if name == "yard.default" {
            Some("yard.default is reserved".to_string())
        } else if ComponentId::parse(name).is_err() {
            Some(format!("invalid named layout ID {name:?}"))
        } else if !name.starts_with(&format!("{}.", self.name)) {
            Some(format!(
                "named layout {name} is outside extension {}'s namespace",
                self.name
            ))
        } else if cx
            .default_global::<Registry>()
            .named_layouts
            .contains_key(name)
        {
            Some(format!("named layout {name} is already registered"))
        } else {
            None
        };
        if let Some(reason) = refusal {
            let _group = tracing::info_span!(
                "named-layout-register",
                name,
                extension = self.name.as_str(),
                operations = 0usize
            )
            .entered();
            log::error!("{reason}");
            return;
        }
        let mut layout = NamedLayout {
            extension: self.name.clone(),
            operations: Vec::new(),
        };
        build(&mut layout);
        let _group = tracing::info_span!(
            "named-layout-register",
            name,
            extension = self.name.as_str(),
            operations = layout.operations.len()
        )
        .entered();
        cx.default_global::<Registry>()
            .named_layouts
            .insert(name.into(), layout);
        tracing::debug!("registered");
    }

    /// Shows a registered layout with its own saved user layer.
    pub fn show_layout(&self, window: &mut Window, cx: &mut App, name: &str) {
        let _window_scope = window_scope(window, cx);
        let state_handle = state_of(window.window_handle().window_id(), cx);
        let from = state_handle
            .as_ref()
            .map_or("yard.default".into(), |state| {
                state.borrow().shown_layout.clone()
            });
        let props_span = tracing::info_span!("layout-switch", from = from.as_str(), to = name);
        let _group = props_span.enter();
        let Some(state_handle) = state_handle else {
            tracing::info!("no window");
            return;
        };
        if from.as_str() == name {
            let unavailable = state_handle.borrow_mut().unavailable_layout.take();
            if let Some(unavailable) = unavailable {
                tracing::debug!(unavailable, "selected the default layout");
                super::session::layout_changed(cx);
            } else {
                tracing::debug!("already shown");
            }
            return;
        }
        let named = cx
            .default_global::<Registry>()
            .named_layouts
            .get(name)
            .cloned();
        if name != "yard.default" && named.is_none() {
            tracing::info!(name, "no named layout");
            return;
        }
        let focused = focused_node(window, cx);
        let before = LayoutBefore::capture(&state_handle.borrow());
        {
            let mut layout_state = state_handle.borrow_mut();
            // The main window reads its layers from its files; the copy
            // kept here is what the session saves for it.
            let operations = layout_state.saved_user_layer();
            layout_state
                .saved_layers
                .insert(from.to_string(), operations);
            let registry = cx.global::<Registry>();
            layout_state.closing_tabs.clear();
            layout_state.closed_tabs.clear();
            layout_state.shown_layout = name.to_string().into();
            layout_state.unavailable_layout = None;
            layout_state.kept_operations.clear();
            layout_state.named_nodes.clear();
            *layout_state.tree.borrow_mut() = Layers::new(layout_state.startup_tree.clone());
            if name != "yard.default" && registry.named_layout_files.is_none() {
                if !layout_state.warned_named_files {
                    log::warn!("named layout files are not set; user layers live in memory only");
                    layout_state.warned_named_files = true;
                }
                tracing::debug!("named layout user layer is in memory");
            }
        }
        let mut retired = RetiredReplay::default();
        if let Some(named) = named {
            apply_named_layout(&state_handle, cx, named, &mut retired);
        }
        state_handle.borrow().tree.borrow_mut().set_default();
        let session_file = state_handle
            .borrow()
            .session_layers
            .as_ref()
            .filter(|(_, given)| given.contains(name))
            .map(|(file, _)| file.clone());
        if let Some(file) = session_file {
            if let Some(path) = layout_path(cx.global::<Registry>(), &state_handle.borrow()) {
                check_layout_file(cx, &path);
            }
            state_handle.borrow_mut().item_new_pending.clear();
            let saved = state_handle
                .borrow()
                .saved_layers
                .get(name)
                .cloned()
                .unwrap_or_default();
            apply_session_layer(&state_handle, cx, &file, saved, &mut retired);
        } else if layout_path(cx.global::<Registry>(), &state_handle.borrow()).is_some() {
            restore(&state_handle, cx, &mut retired);
        } else {
            state_handle.borrow_mut().item_new_pending.clear();
            let saved = state_handle
                .borrow()
                .saved_layers
                .get(name)
                .cloned()
                .unwrap_or_default();
            let _group = tracing::info_span!("layout-restore", layout = name).entered();
            apply_restored(&state_handle, cx, saved, &mut retired);
        }
        layout_changed(
            &state_handle,
            LayoutChange::Switch { before, focused },
            Some(window),
            cx,
            &props_span,
        );
    }

    /// Adds a new node at the end of a parent's declared slot and creates its view.
    pub fn add(
        &self,
        window: &mut Window,
        cx: &mut App,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
    ) {
        self.add_internal(
            window,
            cx,
            node,
            component,
            parent,
            slot,
            Ok(Props::new()),
            Position::Last,
        );
    }

    /// Adds a new node at a position in a parent's declared slot and creates its view.
    #[allow(clippy::too_many_arguments)]
    pub fn add_at(
        &self,
        window: &mut Window,
        cx: &mut App,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
        at: Position,
    ) {
        self.add_internal(
            window,
            cx,
            node,
            component,
            parent,
            slot,
            Ok(Props::new()),
            at,
        );
    }

    /// Adds a new node with the props and at the position of `placement`, and creates its view.
    #[allow(clippy::too_many_arguments)]
    pub fn add_with(
        &self,
        window: &mut Window,
        cx: &mut App,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
        placement: Placement,
    ) {
        self.add_internal(
            window,
            cx,
            node,
            component,
            parent,
            slot,
            placement_props(placement.props),
            placement.at,
        );
    }

    /// Adds a new node with props at the end of a parent's declared slot and creates its view.
    #[allow(clippy::too_many_arguments)]
    pub fn add_with_props(
        &self,
        window: &mut Window,
        cx: &mut App,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
        props: impl serde::Serialize,
    ) {
        self.add_internal(
            window,
            cx,
            node,
            component,
            parent,
            slot,
            encode_props(props),
            Position::Last,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn add_internal(
        &self,
        window: &mut Window,
        cx: &mut App,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
        props: Result<Props, String>,
        at: Position,
    ) {
        run_window_op(&self.name, window, cx, "add", node, |extension, id| {
            let props = props?;
            let component = ComponentId::parse(component)
                .map_err(|error| format!("invalid component ID {component:?}: {error}"))?;
            let parent = operation_id(parent)
                .map_err(|error| format!("invalid parent ID {parent:?}: {error}"))?;
            let slot = SlotName::parse(slot)
                .map_err(|error| format!("invalid slot name {slot:?}: {error}"))?;
            Ok(Operation::Add {
                node: Node {
                    id,
                    component,
                    extension,
                    props,
                },
                parent,
                slot,
                at,
            })
        });
    }

    /// Sets or clears keys on a node's props in `window` and tells its view.
    pub fn set_props(
        &self,
        window: &mut Window,
        cx: &mut App,
        node: &str,
        props: impl serde::Serialize,
    ) {
        let props = encode_props(props);
        run_window_op(&self.name, window, cx, "props", node, |_, node| {
            Ok(Operation::SetProps {
                node,
                props: props?,
            })
        });
    }

    /// Removes a non-root node and its subtree in `window`, dropping their views.
    pub fn remove(&self, window: &mut Window, cx: &mut App, node: &str) {
        run_window_op(&self.name, window, cx, "remove", node, |_, node| {
            Ok(Operation::Remove { node })
        });
    }

    /// Moves a non-root node with its subtree into a declared slot at `index` in `window`.
    pub fn move_node(
        &self,
        window: &mut Window,
        cx: &mut App,
        node: &str,
        parent: &str,
        slot: &str,
        index: usize,
    ) {
        self.move_to(window, cx, node, parent, slot, Position::Index(index));
    }

    /// Moves a non-root node with its subtree to a position in a declared slot in `window`.
    pub fn move_to(
        &self,
        window: &mut Window,
        cx: &mut App,
        node: &str,
        parent: &str,
        slot: &str,
        at: Position,
    ) {
        run_window_op(&self.name, window, cx, "move", node, |_, node| {
            let parent = operation_id(parent)
                .map_err(|error| format!("invalid parent ID {parent:?}: {error}"))?;
            let slot = SlotName::parse(slot)
                .map_err(|error| format!("invalid slot name {slot:?}: {error}"))?;
            Ok(Operation::Move {
                node,
                parent,
                slot,
                at,
            })
        });
    }

    /// Hides or shows a non-root node in `window` while retaining its view.
    pub fn set_hidden(&self, window: &mut Window, cx: &mut App, node: &str, hidden: bool) {
        let op = if hidden { "hide" } else { "show" };
        run_window_op(&self.name, window, cx, op, node, |_, node| {
            Ok(Operation::SetHidden { node, hidden })
        });
    }

    /// Zooms a shown non-root node in `window` without changing the layout tree.
    pub fn set_zoomed(&self, window: &mut Window, cx: &mut App, node: &str) {
        let _window_scope = window_scope(window, cx);
        let _group = tracing::info_span!("zoom", node, extension = self.name.as_str()).entered();
        let Some(state) = query_state(window, cx) else {
            return;
        };
        zoom_in(&state, Some(window), cx, node);
    }

    /// Restores the tree of `window` with its existing views, shares, and tab selection.
    pub fn zoom_out(&self, window: &mut Window, cx: &mut App) {
        let _window_scope = window_scope(window, cx);
        let _group = tracing::info_span!("zoom-out", extension = self.name.as_str()).entered();
        let Some(state) = query_state(window, cx) else {
            return;
        };
        zoom_out_in(&state, Some(window), cx);
    }

    /// Declares a placed node hidden in the default layout.
    pub fn hide_at_start(&self, cx: &mut App, node: &str) {
        let props_span = tracing::info_span!(
            "layout-op",
            op = "hide",
            node,
            extension = self.name.as_str()
        );
        let _group = props_span.enter();
        let registry = cx.default_global::<Registry>();
        if registry.ever_opened {
            tracing::info!("the window is open; hide the node with set_hidden");
            return;
        }
        let state = registry.default.clone();
        run_op_in(
            &self.name,
            &state,
            None,
            cx,
            node,
            &props_span,
            |_, node| Ok(Operation::SetHidden { node, hidden: true }),
        );
    }

    /// Declares a placed node zoomed in the default layout.
    pub fn zoom_at_start(&self, cx: &mut App, node: &str) {
        let _group = tracing::info_span!("zoom", node, extension = self.name.as_str()).entered();
        let registry = cx.default_global::<Registry>();
        if registry.ever_opened {
            tracing::info!("the window is open; zoom the node with set_zoomed");
            return;
        }
        let state = registry.default.clone();
        zoom_in(&state, None, cx, node);
    }

    /// Drops runtime operations and reconciles the default tree and view state.
    pub fn reset_layout(&self, window: &mut Window, cx: &mut App) {
        let _window_scope = window_scope(window, cx);
        let props_span = tracing::info_span!("layout-reset", extension = self.name.as_str());
        let _group = props_span.enter();
        let Some(state_handle) = state_of(window.window_handle().window_id(), cx) else {
            tracing::info!("no window");
            return;
        };
        let (before, added) = {
            let mut state = state_handle.borrow_mut();
            let has_applied = !state.tree.borrow().user_layer().is_empty();
            let before = (has_applied || !state.kept_operations.is_empty())
                .then(|| LayoutBefore::capture(&state));
            state.closing_tabs.clear();
            state.closed_tabs.clear();
            state.item_new_pending.clear();
            let Some(before) = before else {
                state.tree.borrow_mut().reset();
                let zoomed = state.zoomed.take();
                drop(state);
                if let Some(node) = zoomed {
                    tracing::debug!(node = %node, "zoom cleared");
                    state_changed(cx);
                    window.refresh();
                }
                return;
            };
            let added = state
                .tree
                .borrow()
                .user_layer()
                .iter()
                .filter_map(|op| match op {
                    Operation::Add { node, .. } => Some(node.id.clone()),
                    _ => None,
                })
                .collect();
            if has_applied {
                state.tree.borrow_mut().reset();
            }
            if !state.kept_operations.is_empty() {
                tracing::debug!(
                    dropped = state.kept_operations.len(),
                    "kept operations dropped"
                );
                state.kept_operations.clear();
            }
            (before, added)
        };
        layout_changed(
            &state_handle,
            LayoutChange::Reset { before, added },
            Some(window),
            cx,
            &props_span,
        );
    }

    /// Registers the first factory for a valid component ID.
    pub fn register(
        &self,
        cx: &mut App,
        component: &str,
        slots: &[&str],
        create: impl Fn(&NodeId, Slots, &mut Window, &mut App) -> AnyView + 'static,
    ) {
        self.register_factory(
            cx,
            component,
            slots,
            Rc::new(move |node, slots, window, cx| create(&node.id, slots, window, cx)),
        );
    }

    /// Gives a model from each node of this component to its descendants.
    pub fn provide<M: 'static>(
        &self,
        cx: &mut App,
        component: &str,
        create: impl Fn(&NodeId, &mut App) -> Entity<M> + 'static,
    ) {
        let model = model_name::<M>();
        let _group =
            tracing::info_span!("context-declare", component, model, kind = "provide").entered();
        let Some(component) = self.context_component(component) else {
            return;
        };
        let providers = cx
            .default_global::<Registry>()
            .providers
            .entry(component.clone())
            .or_default();
        if providers
            .iter()
            .any(|provider| provider.model == TypeId::of::<M>())
        {
            log::error!("component {component} already provides a {model} model");
            return;
        }
        providers.push(Provider {
            model: TypeId::of::<M>(),
            name: model,
            create: Rc::new(move |node, cx| create(node, cx).into()),
        });
        tracing::debug!("declared");
    }

    /// Gives a model to the whole window, retaining the first of its type.
    pub fn provide_window<M: 'static>(&self, cx: &mut App, model: Entity<M>) {
        let name = model_name::<M>();
        let _group = tracing::info_span!(
            "context-declare",
            component = "window",
            model = name,
            kind = "window"
        )
        .entered();
        match cx
            .default_global::<Registry>()
            .window_contexts
            .entry(TypeId::of::<M>())
        {
            Entry::Vacant(entry) => {
                entry.insert(model.into());
                tracing::debug!("declared");
            }
            Entry::Occupied(_) => log::error!("the window already provides a {name} model"),
        }
    }

    /// Requires a model above each node of this component.
    pub fn require_context<M: 'static>(&self, cx: &mut App, component: &str) {
        let model = model_name::<M>();
        let _group =
            tracing::info_span!("context-declare", component, model, kind = "require").entered();
        let Some(component) = self.context_component(component) else {
            return;
        };
        let requirements = cx
            .default_global::<Registry>()
            .requirements
            .entry(component.clone())
            .or_default();
        if requirements.iter().any(|(id, _)| *id == TypeId::of::<M>()) {
            log::error!("component {component} already requires a {model} model");
            return;
        }
        requirements.push((TypeId::of::<M>(), model));
        tracing::debug!("declared");
    }

    fn context_component(&self, component: &str) -> Option<ComponentId> {
        let id = match ComponentId::parse(component) {
            Ok(id) => id,
            Err(error) => {
                log::error!("invalid component ID {component:?}: {error}");
                return None;
            }
        };
        if id.as_str().split('.').next() != Some(self.name.as_str()) {
            log::error!(
                "extension {} cannot declare contexts for component {component}",
                self.name
            );
            return None;
        }
        Some(id)
    }

    /// Declares a slot that repeats its templates for the keys of `M`.
    pub fn item_slot<M: Items>(&self, cx: &mut App, node: &str, slot: &str) {
        let model = model_name::<M>();
        let _group = tracing::info_span!("item-slot-declare", node, slot, model).entered();
        if self.declare_item_slot::<M>(cx, node, slot, false) {
            schedule_registration_items(cx);
        }
    }

    /// Declares the slot `children` of the `yard.tabs` node `node` an item
    /// slot over `M`, whose tabs close and add items through the model.
    pub fn item_tabs<M: ItemTabs>(&self, cx: &mut App, node: &str) {
        let model = model_name::<M>();
        let slot = "children";
        let _group = tracing::info_span!("item-slot-declare", node, slot, model).entered();
        if !self.declare_item_slot::<M>(cx, node, slot, true) {
            return;
        }
        let id = NodeId::parse(node).expect("declared item slot");
        cx.default_global::<Registry>().item_tabs.insert(
            id,
            ItemTabsHooks {
                model: TypeId::of::<M>(),
                name: model,
                close: Rc::new(|entity, key, window, cx| {
                    let entity = entity.clone().downcast::<M>().expect("declared item model");
                    entity.update(cx, |model, cx| model.close_item(key, window, cx));
                }),
                new: Rc::new(|entity, window, cx| {
                    let entity = entity.clone().downcast::<M>().expect("declared item model");
                    entity.update(cx, |model, cx| model.new_item(window, cx));
                }),
            },
        );
        tracing::debug!("item tabs");
        schedule_registration_items(cx);
    }

    /// Declares an item slot inside the caller's group; `tabs` also requires
    /// the node to be a `yard.tabs`. Returns whether it was declared.
    fn declare_item_slot<M: Items>(
        &self,
        cx: &mut App,
        node: &str,
        slot: &str,
        tabs: bool,
    ) -> bool {
        let model = model_name::<M>();
        let id = match NodeId::parse(node) {
            Ok(id) => id,
            Err(error) => {
                log::error!("invalid node ID {node:?}: {error}");
                return false;
            }
        };
        let name = match SlotName::parse(slot) {
            Ok(name) => name,
            Err(error) => {
                log::error!("invalid slot name {slot:?}: {error}");
                return false;
            }
        };

        let state_handle = window_state(cx);
        let layout_state = state_handle.borrow();
        let registry = cx.default_global::<Registry>();
        {
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let Some(placed) = node_of(layers.current(), &id) else {
                log::error!("node {node} is not in the tree");
                return false;
            };
            if placed.extension != self.name {
                log::error!(
                    "extension {} cannot declare an item slot on node {node} placed by {}",
                    self.name,
                    placed.extension
                );
                return false;
            }
            if tabs && placed.component.as_str() != "yard.tabs" {
                log::error!(
                    "node {node} is a {}, not a yard.tabs: it cannot have item tabs",
                    placed.component
                );
                return false;
            }
            if let Some(component) = registry.components.get(&placed.component)
                && !component.slots.contains(&name)
            {
                log::error!(
                    "component {} does not declare slot {slot}",
                    placed.component
                );
                return false;
            }
        }
        let address = (id, slot.to_owned());
        if registry.item_slots.contains_key(&address) {
            log::error!("slot {node}.{slot} is already an item slot");
            return false;
        }
        registry.item_slots.insert(
            address,
            ItemDeclaration {
                model: TypeId::of::<M>(),
                name: model,
                read: Rc::new(|entity, cx| {
                    entity
                        .clone()
                        .downcast::<M>()
                        .expect("declared item model")
                        .read(cx)
                        .items()
                }),
                observe: Rc::new(|entity, window, cx| {
                    let entity = entity.clone().downcast::<M>().expect("declared item model");
                    let window = window.window_handle();
                    cx.observe(&entity, move |entity, cx| {
                        let model = entity.entity_id();
                        // Fails only when the window has gone.
                        window
                            .update(cx, |_, window, cx| {
                                item_model_notified(model, window, cx);
                            })
                            .ok();
                    })
                }),
            },
        );
        tracing::debug!("declared");
        true
    }

    /// Declares a slot of this extension's component a slot for one node.
    pub fn slot_for_one(&self, cx: &mut App, component: &str, slot: &str) {
        let _group = tracing::info_span!("slot-declare", component, slot).entered();
        let component = match ComponentId::parse(component) {
            Ok(component) => component,
            Err(error) => {
                log::error!("invalid component ID {component:?}: {error}");
                return;
            }
        };
        let slot = match SlotName::parse(slot) {
            Ok(slot) => slot,
            Err(error) => {
                log::error!("invalid slot name {slot:?}: {error}");
                return;
            }
        };
        if component.as_str().split('.').next() != Some(self.name.as_str()) {
            log::error!(
                "extension {} cannot declare slot {component}.{slot} for one",
                self.name
            );
            return;
        }

        let registry = cx.default_global::<Registry>();
        if let Some(registered) = registry.components.get(&component)
            && !registered.slots.contains(&slot)
        {
            log::error!("component {component} does not declare slot {slot}");
            return;
        }
        if registry
            .slots_for_one
            .contains(&(component.clone(), slot.clone()))
        {
            log::error!("slot {component}.{slot} is already declared for one");
            return;
        }
        registry.slots_for_one.push((component, slot));
        tracing::debug!("slot for one");
    }

    /// Declares a component of this extension required: its nodes, and the
    /// nodes above them, cannot be hidden or removed.
    pub fn require(&self, cx: &mut App, component: &str) {
        let _group = tracing::info_span!("component-require", component).entered();
        let component = match ComponentId::parse(component) {
            Ok(component) => component,
            Err(error) => {
                log::error!("invalid component ID {component:?}: {error}");
                return;
            }
        };
        if component.as_str().split('.').next() != Some(self.name.as_str()) {
            log::error!(
                "extension {} cannot require component {component}",
                self.name
            );
            return;
        }
        if cx
            .default_global::<Registry>()
            .required
            .insert(component.clone())
        {
            tracing::debug!("required");
        } else {
            log::error!("component {component} is already required");
        }
    }

    /// Declares the sizes of a component of this extension, in rems: the
    /// smallest a split may make it, and the size it starts at along a split.
    pub fn size_hints(&self, cx: &mut App, component: &str, hints: SizeHints) {
        let _group = tracing::info_span!("size-hints", component).entered();
        let component = match ComponentId::parse(component) {
            Ok(component) => component,
            Err(error) => {
                log::error!("invalid component ID {component:?}: {error}");
                return;
            }
        };
        if component.as_str().split('.').next() != Some(self.name.as_str()) {
            log::error!(
                "extension {} cannot declare the sizes of component {component}",
                self.name
            );
            return;
        }
        let positive = |size: Rems| size.0.is_finite() && size.0 > 0.;
        if !positive(hints.min.width) || !positive(hints.min.height) {
            log::error!("the minimum size of component {component} is not positive");
            return;
        }
        for (dimension, preferred, min) in [
            ("width", hints.preferred.width, hints.min.width),
            ("height", hints.preferred.height, hints.min.height),
        ] {
            let Some(preferred) = preferred else {
                continue;
            };
            if !positive(preferred) {
                log::error!("the preferred {dimension} of component {component} is not positive");
                return;
            }
            if preferred.0 < min.0 {
                log::error!(
                    "the preferred {dimension} of component {component} is below its minimum"
                );
                return;
            }
        }
        match cx
            .default_global::<Registry>()
            .size_hints
            .entry(component.clone())
        {
            Entry::Vacant(entry) => {
                entry.insert(hints);
            }
            Entry::Occupied(_) => {
                log::error!("component {component} already has size hints");
                return;
            }
        }
        tracing::debug!(min = ?hints.min, preferred = ?hints.preferred, "declared");
        cx.refresh_windows();
    }

    /// Registers the view type that saves and restores a component's state.
    pub fn register_state<V: NodeState + 'static>(&self, cx: &mut App, component: &str) {
        let _group = tracing::info_span!("state-register", component = %component).entered();
        let component = match ComponentId::parse(component) {
            Ok(component) => component,
            Err(error) => {
                log::error!("invalid component ID {component:?}: {error}");
                return;
            }
        };
        if component.as_str().split('.').next() != Some(self.name.as_str()) {
            log::error!(
                "extension {} cannot register state for component {component}",
                self.name
            );
            return;
        }
        match cx.default_global::<Registry>().states.entry(component) {
            Entry::Vacant(entry) => {
                entry.insert(StateRegistration {
                    view_type: TypeId::of::<V>(),
                    save: |view, cx| {
                        let entity = view
                            .clone()
                            .downcast::<V>()
                            .expect("checked state view type");
                        entity.read(cx).save_state(cx)
                    },
                    restore: |view, state, window, cx| {
                        let entity = view
                            .clone()
                            .downcast::<V>()
                            .expect("checked state view type");
                        entity.update(cx, |view, cx| view.restore_state(state, window, cx));
                    },
                });
                tracing::debug!("registered");
            }
            Entry::Occupied(entry) => log::error!("component {} already has state", entry.key()),
        }
    }

    /// Registers the view type that supplies a component's titles.
    pub fn register_title<V: Titled + 'static>(&self, cx: &mut App, component: &str) {
        let _group = tracing::info_span!("title-register", component).entered();
        let component = match ComponentId::parse(component) {
            Ok(component) => component,
            Err(error) => {
                log::error!("invalid component ID {component:?}: {error}");
                return;
            }
        };
        if component.as_str().split('.').next() != Some(self.name.as_str()) {
            log::error!(
                "extension {} cannot register titles for component {component}",
                self.name
            );
            return;
        }
        match cx.default_global::<Registry>().titles.entry(component) {
            Entry::Vacant(entry) => {
                entry.insert(Rc::new(|view, cx| {
                    let entity = view.clone().downcast::<V>().ok()?;
                    let view = entity.read(cx);
                    Some((view.title(cx), view.icon(cx), view.edited(cx)))
                }));
                tracing::debug!("gives titles");
            }
            Entry::Occupied(entry) => log::error!("component {} already gives titles", entry.key()),
        }
    }

    /// Declares that the views of a component of this extension can say they
    /// are empty, so that their containers give them no room while they are.
    pub fn register_empty<V: Emptiable + 'static>(&self, cx: &mut App, component: &str) {
        let _group = tracing::info_span!("empty-register", component).entered();
        let component = match ComponentId::parse(component) {
            Ok(component) => component,
            Err(error) => {
                log::error!("invalid component ID {component:?}: {error}");
                return;
            }
        };
        if component.as_str().split('.').next() != Some(self.name.as_str()) {
            log::error!(
                "extension {} cannot declare the emptiness of component {component}",
                self.name
            );
            return;
        }
        match cx.default_global::<Registry>().empties.entry(component) {
            Entry::Vacant(entry) => {
                entry.insert(Rc::new(|view, cx| {
                    let entity = view.clone().downcast::<V>().ok()?;
                    Some(entity.read(cx).is_empty(cx))
                }));
                tracing::debug!("can be empty");
            }
            Entry::Occupied(entry) => {
                log::error!("component {} already declares its emptiness", entry.key())
            }
        }
    }

    /// Registers a component whose view is created from and told typed props.
    pub fn register_with_props<P, V>(
        &self,
        cx: &mut App,
        component: &str,
        slots: &[&str],
        create: impl Fn(P, &NodeId, Slots, &mut Window, &mut Context<V>) -> V + 'static,
    ) where
        P: serde::Serialize + serde::de::DeserializeOwned + Default + 'static,
        V: PropsView<P> + 'static,
    {
        self.register_factory(
            cx,
            component,
            slots,
            Rc::new(move |node, slots, window, cx| {
                let parsed = read_props::<P>(&node.id, &node.component, &node.props);
                let node_id = node.id.clone();
                let entity = cx.new(|cx| create(parsed, &node_id, slots, window, cx));
                let weak = entity.downgrade();
                let tell_node = node.id.clone();
                let tell_component = node.component.clone();
                let teller: Teller = Rc::new(move |props, cx| {
                    let Some(entity) = weak.upgrade() else {
                        return;
                    };
                    let parsed = read_props::<P>(&tell_node, &tell_component, props);
                    entity.update(cx, |view, cx| {
                        view.set_props(parsed, cx);
                        cx.notify();
                    });
                    tracing::debug!(node = %tell_node, "view told");
                });
                if let Some(state) = state_of(window.window_handle().window_id(), cx) {
                    state.borrow().nodes.entry(&node.id).teller = Some(teller);
                }
                entity.into()
            }),
        );
    }

    fn register_factory(&self, cx: &mut App, component: &str, slots: &[&str], create: Factory) {
        let _group =
            tracing::info_span!("component-register", component, slots = slots.join(",")).entered();
        let component = match ComponentId::parse(component) {
            Ok(component) => component,
            Err(error) => {
                log::error!("invalid component ID {component:?}: {error}");
                return;
            }
        };
        if component.as_str().split('.').next() != Some(self.name.as_str()) {
            log::error!(
                "extension {} cannot register component {component}",
                self.name
            );
            return;
        }
        let mut names = Vec::new();
        for slot in slots {
            let name = match SlotName::parse(slot) {
                Ok(name) => name,
                Err(error) => {
                    log::error!("invalid slot name {slot:?}: {error}");
                    return;
                }
            };
            if names.contains(&name) {
                log::error!("component {component} declares slot {name} twice");
                return;
            }
            names.push(name);
        }

        let state_handle = window_state(cx);
        let layout_state = state_handle.borrow();
        let registry = cx.default_global::<Registry>();
        if !registry.components.contains_key(&component) {
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            registry.item_slots.retain(|(node, slot), declaration| {
                if component_of(layers.current(), node) == Some(&component)
                    && !names.iter().any(|name| name.as_str() == slot)
                {
                    let _group = tracing::info_span!(
                        "item-slot-declare",
                        node = node.as_str(),
                        slot,
                        model = declaration.name
                    )
                    .entered();
                    log::error!("component {component} does not declare slot {slot}");
                    false
                } else {
                    true
                }
            });
            drop(layers);
            registry.slots_for_one.retain(|(declared_component, slot)| {
                if declared_component == &component && !names.contains(slot) {
                    log::error!("component {component} does not declare slot {slot}");
                    false
                } else {
                    true
                }
            });
        }
        match registry.components.entry(component.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(Component {
                    slots: names,
                    create,
                });
                tracing::debug!("registered");
            }
            Entry::Occupied(entry) => {
                log::error!("component {} is already registered", entry.key())
            }
        }
        drop(layout_state);
        retry_registered_component(cx, &component);
        schedule_registration_items(cx);
    }

    /// Places a valid root, whether or not its component is registered yet.
    pub fn place_root(&self, cx: &mut App, node: &str, component: &str) {
        self.place_root_internal(cx, node, component, Ok(Props::new()));
    }

    /// Places a valid root with props, whether or not its component is registered yet.
    pub fn place_root_with_props(
        &self,
        cx: &mut App,
        node: &str,
        component: &str,
        props: impl serde::Serialize,
    ) {
        self.place_root_internal(cx, node, component, encode_props(props));
    }

    fn place_root_internal(
        &self,
        cx: &mut App,
        node: &str,
        component: &str,
        props: Result<Props, String>,
    ) {
        let _group = tracing::info_span!("root-place", node, component).entered();
        if refuse_retired_id(node) {
            return;
        }
        if no_window(cx) {
            tracing::info!("no window");
            return;
        }
        let state_handle = window_state(cx);
        if state_handle.borrow().default_fixed {
            tracing::info!("the window is open; add the node with add");
            return;
        }
        let props = match props {
            Ok(props) => props,
            Err(message) => {
                log::error!("{message}");
                return;
            }
        };
        let id = match NodeId::parse(node) {
            Ok(id) => id,
            Err(error) => {
                log::error!("invalid node ID {node:?}: {error}");
                return;
            }
        };
        let component = match ComponentId::parse(component) {
            Ok(component) => component,
            Err(error) => {
                log::error!("invalid component ID {component:?}: {error}");
                return;
            }
        };
        if component.as_str().split('.').next() != Some(self.name.as_str())
            && component.as_str().split('.').next() != Some("yard")
        {
            log::error!("extension {} cannot place component {component}", self.name);
            return;
        }
        if is_frame_component(&component) {
            tracing::info!(
                node = %id,
                component = %component,
                extension = %self.name,
                "the window's frame belongs to the shell",
            );
            return;
        }

        if let Some(region) = side_bars::excluded_slot(side_bars::config(cx), "body") {
            tracing::info!(?region, reason = "region left out", "placement refused");
            return;
        }
        let mut layout_state = state_handle.borrow_mut();
        let registry = cx.default_global::<Registry>();
        if let Some(root) = &layout_state.extension_root {
            tracing::info!(
                node = %id,
                component = %component,
                extension = %self.name,
                root = %root,
                "a root is already placed",
            );
            return;
        }
        let parent = NodeId::parse("body").unwrap();
        let children = SlotName::parse("children").unwrap();
        if let Some(reason) = context_rule_error(
            registry,
            layout_state.tree.borrow().current(),
            &id,
            Some(&component),
            &parent,
        ) {
            tracing::info!("{reason}");
            return;
        }
        let placed = layout_state
            .tree
            .borrow_mut()
            .current_mut()
            .expect("startup placement is open")
            .place(
                Node {
                    id: id.clone(),
                    component,
                    extension: self.name.clone(),
                    props,
                },
                &parent,
                children,
            );
        if placed.is_ok() {
            layout_state.extension_root = Some(id);
        }
    }

    /// Places a node under an already placed parent.
    pub fn place(&self, cx: &mut App, node: &str, component: &str, parent: &str, slot: &str) {
        self.place_internal(
            cx,
            node,
            component,
            parent,
            slot,
            Ok(Props::new()),
            Position::Last,
        );
    }

    /// Places a node at a position under an already placed parent.
    pub fn place_at(
        &self,
        cx: &mut App,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
        at: Position,
    ) {
        self.place_internal(cx, node, component, parent, slot, Ok(Props::new()), at);
    }

    /// Places a node with the props and at the position of `placement`.
    pub fn place_with(
        &self,
        cx: &mut App,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
        placement: Placement,
    ) {
        self.place_internal(
            cx,
            node,
            component,
            parent,
            slot,
            placement_props(placement.props),
            placement.at,
        );
    }

    /// Places a node with props under an already placed parent.
    pub fn place_with_props(
        &self,
        cx: &mut App,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
        props: impl serde::Serialize,
    ) {
        self.place_internal(
            cx,
            node,
            component,
            parent,
            slot,
            encode_props(props),
            Position::Last,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn place_internal(
        &self,
        cx: &mut App,
        node: &str,
        component: &str,
        parent: &str,
        slot: &str,
        props: Result<Props, String>,
        at: Position,
    ) {
        let _group = tracing::info_span!("node-place", node, component, parent, slot).entered();
        if refuse_retired_id(node) {
            return;
        }
        if no_window(cx) {
            tracing::info!("no window");
            return;
        }
        let state_handle = window_state(cx);
        if state_handle.borrow().default_fixed {
            tracing::info!("the window is open; add the node with add");
            return;
        }
        let props = match props {
            Ok(props) => props,
            Err(message) => {
                log::error!("{message}");
                return;
            }
        };
        let id = match NodeId::parse(node) {
            Ok(id) => id,
            Err(error) => {
                log::error!("invalid node ID {node:?}: {error}");
                return;
            }
        };
        let component = match ComponentId::parse(component) {
            Ok(component) => component,
            Err(error) => {
                log::error!("invalid component ID {component:?}: {error}");
                return;
            }
        };
        if component.as_str().split('.').next() != Some(self.name.as_str())
            && component.as_str().split('.').next() != Some("yard")
        {
            log::error!("extension {} cannot place component {component}", self.name);
            return;
        }
        let parent = match NodeId::parse(parent) {
            Ok(parent) => parent,
            Err(error) => {
                log::error!("invalid parent ID {parent:?}: {error}");
                return;
            }
        };
        let slot = match SlotName::parse(slot) {
            Ok(slot) => slot,
            Err(error) => {
                log::error!("invalid slot name {slot:?}: {error}");
                return;
            }
        };
        if is_frame_component(&component) || is_frame_slot(&parent, &slot) {
            tracing::info!(
                node = %id,
                component = %component,
                extension = %self.name,
                parent = %parent,
                slot = %slot,
                "the window's frame belongs to the shell",
            );
            return;
        }
        if is_bar(&parent) {
            tracing::info!(parent = %parent, slot = %slot, "the bars take only items");
            return;
        }
        if let Some(region) = side_bars::excluded_slot(side_bars::config(cx), parent.as_str()) {
            tracing::info!(?region, reason = "region left out", "placement refused");
            return;
        }
        if let Some(reason) = slot_count_rule_error(
            cx.global::<Registry>(),
            state_handle.borrow().tree.borrow().current(),
            &parent,
            &slot,
            None,
        ) {
            tracing::info!("{reason}");
            return;
        }
        if let Some(reason) = context_rule_error(
            cx.global::<Registry>(),
            state_handle.borrow().tree.borrow().current(),
            &id,
            Some(&component),
            &parent,
        ) {
            tracing::info!("{reason}");
            return;
        }
        // place_at logs its refusal as INFO.
        state_handle
            .borrow()
            .tree
            .borrow_mut()
            .current_mut()
            .expect("startup placement is open")
            .place_at(
                Node {
                    id,
                    component,
                    extension: self.name.clone(),
                    props,
                },
                &parent,
                slot,
                at,
            )
            .ok();
    }

    /// Binds default keys for actions in the given key contexts. The keymap
    /// keeps them as written and builds them again when the keyboard layout
    /// changes; a binding it cannot build is skipped with an `INFO`.
    pub fn bind_keys(&self, cx: &mut App, bindings: &[(&str, Box<dyn Action>, &str)]) {
        let _group = tracing::info_span!(
            "keys-bind",
            extension = self.name.as_str(),
            count = bindings.len(),
        )
        .entered();
        let mut specs = Vec::with_capacity(bindings.len());
        for (keys, action, context) in bindings {
            if let Err(error) = KeyBindingContextPredicate::parse(context) {
                log::error!("invalid key context {context:?} for keys {keys:?}: {error}");
                continue;
            }
            specs.push(yard_keymap::BindingSpec::new(
                *keys,
                action.boxed_clone(),
                Some(context),
                yard_keymap::BindingSource::Extension(self.name.clone()),
            ));
        }
        // The keymap keeps them, to build them again for another keyboard
        // layout; one it cannot build is refused at INFO.
        let bound = yard_keymap::register_bindings(cx, specs.clone());
        for (spec, bound) in specs.iter().zip(bound) {
            if bound {
                tracing::debug!(
                    keys = spec.keystrokes.as_str(),
                    action = spec.action_name,
                    context = spec.context.as_deref().unwrap_or(""),
                    "bound"
                );
            }
        }
    }

    /// Registers a window-wide handler for an action in the extension's namespace.
    pub fn on_action<A: Action>(
        &self,
        cx: &mut App,
        handler: impl Fn(&A, &mut Window, &mut App) + 'static,
    ) {
        let action = A::name_for_type();
        if !action
            .strip_prefix(self.name.as_str())
            .is_some_and(|rest| rest.starts_with("::"))
        {
            log::error!("extension {} cannot handle {action}", self.name);
            return;
        }
        let handler = Rc::new(handler);
        let extension = self.name.clone();
        cx.default_global::<Registry>()
            .action_handlers
            .push(Rc::new(move |div| {
                let handler = handler.clone();
                let extension = extension.clone();
                div.on_action::<A>(move |value, window, cx| {
                    let _window_scope = window_scope(window, cx);
                    let _group = tracing::info_span!(
                        "extension-action",
                        extension = extension.as_str(),
                        action,
                    )
                    .entered();
                    handler(value, window, cx);
                })
            }));
        tracing::debug!(extension = self.name.as_str(), action, "action handled");
    }

    /// Shows a toast in this window.
    pub fn show_toast(&self, toast: yard_ui::Toast, window: &mut Window, cx: &mut App) {
        let _window_scope = window_scope(window, cx);
        if let Some(layer) = toast_layer(window, cx) {
            layer.update(cx, |layer, cx| {
                layer.show_toast(toast.owner(self.name.clone()), cx)
            });
        }
    }

    /// Closes the visible toast if this extension owns it.
    pub fn hide_toast(&self, window: &mut Window, cx: &mut App) {
        self.hide_owned_toast(None, window, cx);
    }

    /// Removes this extension's visible or waiting toast with the given key.
    pub fn hide_toast_key(&self, key: &str, window: &mut Window, cx: &mut App) {
        self.hide_owned_toast(Some(key), window, cx);
    }

    fn hide_owned_toast(&self, key: Option<&str>, window: &mut Window, cx: &mut App) {
        let _window_scope = window_scope(window, cx);
        if let Some(layer) = toast_layer(window, cx) {
            layer.update(cx, |layer, cx| layer.hide_owned(&self.name, key, cx));
        }
    }

    /// Opens immediately if no modal is active. Otherwise requests a toggle
    /// after this update, subject to the active modal's consent.
    pub fn toggle_modal<V: yard_ui::ModalView>(
        &self,
        window: &mut Window,
        cx: &mut App,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    ) {
        let _window_scope = window_scope(window, cx);
        let Some(layer) = modal_layer(window, cx) else {
            return;
        };
        // An open item popup never stays above a modal.
        items::close_popup(window, cx, items::PopupCloseReason::ModalOpened);
        layer.update(cx, |layer, cx| {
            layer.toggle_modal(window, cx, build);
        });
    }

    /// Closes immediately without asking for consent and returns whether a modal closed.
    /// A deferred `toggle_modal` still runs at the end of this update.
    pub fn hide_modal(&self, window: &mut Window, cx: &mut App) -> bool {
        let _window_scope = window_scope(window, cx);
        let Some(layer) = modal_layer(window, cx) else {
            return false;
        };
        layer.update(cx, |layer, cx| {
            layer.hide_modal(yard_ui::ModalHideReason::HideModal, window, cx)
        })
    }

    /// Unlike `hide_modal`, asks the modal for consent and returns whether no modal remains open.
    pub fn request_modal_close(&self, window: &mut Window, cx: &mut App) -> bool {
        let _window_scope = window_scope(window, cx);
        let Some(layer) = modal_layer(window, cx) else {
            return true;
        };
        layer.update(cx, |layer, cx| {
            layer.hide_modal(yard_ui::ModalHideReason::Replaced, window, cx);
            !layer.has_active_modal()
        })
    }

    /// Registers the section `T`, whose key must be this extension's name.
    pub fn register_settings<T: yard_settings::Settings>(&self, cx: &mut App) {
        if T::KEY != self.name {
            log::error!(
                "extension {} cannot declare the section {}",
                self.name,
                T::KEY
            );
            return;
        }
        yard_settings::register::<T>(cx);
    }
}

fn toast_layer(window: &Window, cx: &App) -> Option<Entity<yard_ui::ToastLayer>> {
    Some(
        window
            .root::<Shell>()
            .flatten()?
            .read(cx)
            .toast_layer
            .clone(),
    )
}

/// Returns whether this window shows a toast.
pub fn has_toast(window: &Window, cx: &App) -> bool {
    toast_layer(window, cx).is_some_and(|layer| layer.read(cx).has_active_toast())
}

/// Returns the number of toasts waiting behind the visible toast in this window.
pub fn toast_waiting_count(window: &Window, cx: &App) -> usize {
    toast_layer(window, cx).map_or(0, |layer| layer.read(cx).waiting_count())
}

fn modal_layer(window: &Window, cx: &App) -> Option<Entity<yard_ui::ModalLayer>> {
    let shell = window.root::<Shell>().flatten()?;
    Some(shell.read(cx).modal_layer.clone())
}

/// Returns whether the window's modal layer currently shows a modal.
pub fn has_modal(window: &Window, cx: &App) -> bool {
    modal_layer(window, cx).is_some_and(|layer| layer.read(cx).has_active_modal())
}

/// The window's root view, owning its layout state and node views.
pub struct Shell {
    state: Rc<RefCell<WindowState>>,
    _items: Entity<items::ItemWindow>,
    _bars: Entity<side_bars::WindowBars>,
    _pages: Entity<pages::WindowPages>,
    _menu_bar: Entity<WindowMenuBar>,
    handle: FocusHandle,
    root: Option<AnyView>,
    modal_layer: Entity<yard_ui::ModalLayer>,
    pub(super) toast_layer: Entity<yard_ui::ToastLayer>,
    last_focused: Option<NodeId>,
    _drag_escape: Subscription,
    _focus_lost: Subscription,
    _activation: Subscription,
    _button_layout: Subscription,
    _item_subscriptions: Rc<RefCell<ItemSubscriptions>>,
    _session_bounds: Subscription,
    _release: Subscription,
}

impl Shell {
    fn focus_target_on_loss(&self, window: &Window, cx: &mut App) -> Option<FocusHandle> {
        if let Some(focus) = self.modal_layer.read(cx).focus_target_on_loss(window, cx) {
            return Some(focus);
        }
        let id = window.window_handle().window_id();
        // A pending page transition owns the next focus move and expects the root fallback.
        if pages::transition_due(cx, id) {
            return None;
        }
        let target = window.focus_lost_restore_target(cx)?;
        let inside =
            |container: FocusHandle| container != target && container.contains(&target, window);
        if pages::top(cx, id).is_some() && pages::container(cx, id).is_some_and(inside) {
            return Some(target);
        }
        // Left and right side bars. The region handles only start tab traversal.
        if [2, 4]
            .into_iter()
            .any(|index| side_bars::region_focus(cx, id, index).is_some_and(inside))
        {
            return Some(target);
        }
        let state = self.state.borrow();
        // Emptying or moving a tab can detach its focused control during layout.
        for tabs in state.tabs.iter().filter_map(WeakEntity::upgrade) {
            let tabs = tabs.read(cx);
            if tabs.content == target && tabs.drawn != tabs.selected {
                return Some(tabs.focus.clone());
            }
        }
        let node = node_containing_focus(&state, &target, window, cx)?;
        let layers = state.tree.borrow();
        let component = component_of(layers.current(), &node)?;
        (!matches!(component.as_str(), "yard.row" | "yard.column" | "yard.tabs")).then_some(target)
    }

    fn move_focus(&self, forward: bool, window: &mut Window, cx: &mut App) {
        if self
            .modal_layer
            .update(cx, |layer, cx| layer.move_focus(forward, window, cx))
        {
            return;
        }
        let (direction, step): (_, fn(&mut Window, &mut App)) = if forward {
            ("next", Window::focus_next)
        } else {
            ("previous", Window::focus_prev)
        };
        step(window, cx);
        tracing::trace!(direction, "focus moved");
    }

    fn sync_focus(&mut self, window: &Window, cx: &App) {
        let current = focused_node(window, cx);
        if self.last_focused == current {
            return;
        }
        self.last_focused = current.clone();
        let node = current.as_ref().map_or("none", NodeId::as_str);
        let _group = tracing::info_span!("focus-change", node = %node).entered();
        tracing::debug!("focused");
    }
}

/// Creates the initial nodes once, parent before children, when the window opens.
pub fn new_shell(window: &mut Window, cx: &mut App) -> Entity<Shell> {
    create_shell(window, cx, None, None, None, None)
}

/// Creates a shell with the title override supplied in the window's creation options.
#[doc(hidden)]
pub fn new_shell_with_title(
    window: &mut Window,
    cx: &mut App,
    title: Option<SharedString>,
) -> Entity<Shell> {
    create_shell(window, cx, None, title, None, None)
}

fn request_window_close(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    if let Some(hook) = cx.try_global::<CloseRequestHook>() {
        (hook.close_window)(handle, cx);
        return;
    }

    crate::close_guard::close_window(handle, cx);
}

/// The shell of a window recreated from the session: as `new_shell`, but
/// showing the window's named layout with its user layers.
pub fn new_session_shell(
    window: &mut Window,
    cx: &mut App,
    saved: &SessionWindow,
) -> Entity<Shell> {
    create_shell(window, cx, Some(saved), None, None, saved.bounds)
}

/// Creates a shell during startup session restore using that window's own
/// saved node state (avoiding `last_closed` captured by an earlier close).
#[doc(hidden)]
pub fn new_session_shell_with_state(
    window: &mut Window,
    cx: &mut App,
    saved: &SessionWindow,
    state: crate::SavedWindowState,
) -> Entity<Shell> {
    create_shell(window, cx, Some(saved), None, Some(state), saved.bounds)
}

/// Creates the shell with the resolved bounds passed to GPUI, before the session captures it.
#[doc(hidden)]
pub fn create_shell(
    window: &mut Window,
    cx: &mut App,
    saved: Option<&SessionWindow>,
    opening_title: Option<SharedString>,
    explicit_state: Option<crate::SavedWindowState>,
    opening_bounds: Option<gpui::WindowBounds>,
) -> Entity<Shell> {
    init(cx);
    refresh_always_on_top_menus(cx, Some(window));
    let id = window.window_handle().window_id();
    let owned_state = {
        let registry = cx.default_global::<Registry>();
        let mut default = registry.default.borrow_mut();
        if !registry.ever_opened {
            default.default_fixed = true;
        }
        let mut state = WindowState::new(default.tree.borrow().current().clone());
        state.placement.seed(opening_bounds);
        state.extension_root = default.extension_root.clone();
        state.zoomed = default.zoomed.clone();
        state.startup_tree = state.tree.borrow().current().clone();
        state.tree.borrow_mut().set_default();
        state.default_fixed = true;
        state.main = registry.windows.is_empty();
        Rc::new(RefCell::new(state))
    };
    let items = cx.new(|_| items::ItemWindow::default());
    let bars = cx.new(|_| side_bars::WindowBars::default());
    let pages = cx.new(pages::WindowPages::new);
    let menu_bar = cx.new(|_| WindowMenuBar::default());
    {
        let registry = cx.default_global::<Registry>();
        if opening_title.is_none()
            && let Some(title) = &registry.window_title
        {
            window.set_window_title(title);
            if let Some(titled_windows) = &mut registry.window_title_pending {
                titled_windows.insert(id, title.clone());
            }
        }
        registry.windows.insert(
            id,
            WindowRecord {
                state: Rc::downgrade(&owned_state),
                items: items.downgrade(),
                bars: bars.downgrade(),
                pages: pages.downgrade(),
                menu_bar: menu_bar.downgrade(),
            },
        );
        registry.ever_opened = true;
        remember_active(registry, id);
    }
    if let Some(provider) = cx.try_global::<TitleMenuProvider>() {
        (provider.window_activated)(window, cx);
    }
    if let Some(title) = opening_title {
        set_own_window_title(window, Some(title), cx);
    }
    register_shell_states(cx);
    super::session::window_opened(window, cx);
    // A request to close the window, from its close button or the system,
    // removes it through GPUI, as Zed does: the platform window is then
    // destroyed only after GPUI has let go of it, so nothing reads a window
    // that is gone.
    // Zed removes it once the request has returned, and so does YARD.
    window.on_window_should_close(cx, |window, cx| {
        request_window_close(window, cx);
        false
    });
    let pending_states = state_window_opened(
        cx,
        window.window_handle(),
        saved.is_some(),
        owned_state.borrow().main,
        explicit_state.map(|state| state.0),
    );
    let _window = window_scope(window, cx);
    if let Some(saved) = saved {
        side_bars::restore_state(cx, id, saved.side_bars.clone());
        if pages::restores_session(cx) {
            pages::restore(cx, id, saved.pages.clone(), saved.selected_page.clone());
        }
    }
    pages::restore_startup(cx, id);
    let item_subscriptions = Rc::new(RefCell::new(BTreeMap::new()));
    owned_state.borrow_mut().item_window =
        Some((window.window_handle(), Rc::downgrade(&item_subscriptions)));
    let restored = match saved {
        Some(saved) => restore_session(&owned_state, cx, saved),
        None => restore(&owned_state, cx, &mut RetiredReplay::default()),
    };
    owned_state.borrow_mut().pending_states = pending_states;
    let (frame_root, ext_root) = {
        let state = owned_state.borrow();
        (
            state.tree.borrow().current().root().cloned(),
            state.extension_root.clone(),
        )
    };
    let group = tracing::info_span!("shell-create",
        root = %ext_root.as_ref().map_or("none", NodeId::as_str), window = id.as_u64())
    .entered();
    if ext_root.is_none() {
        tracing::info!("no root placed; the window shows the background");
    }
    let root = frame_root.and_then(|node| create_view(&owned_state, &node, None, window, cx));
    let given_zoom = {
        let mut state = owned_state.borrow_mut();
        state.views_created = true;
        state.given_zoom.take()
    };
    if let Some(given) = given_zoom {
        give_zoom(&owned_state, given);
    } else {
        let invalid = {
            let state = owned_state.borrow();
            state
                .zoomed
                .as_ref()
                .is_some_and(|node| zoom_refusal(&state, node).is_some())
        };
        if invalid {
            let node = owned_state.borrow_mut().zoomed.take().unwrap();
            tracing::debug!(node = %node, "zoom cleared");
        }
    }
    let before_items = owned_state.borrow().item_children.borrow().clone();
    sync_items(&owned_state, window, cx, false);
    if restored || before_items != *owned_state.borrow().item_children.borrow() {
        notify_layout(&owned_state, cx);
    }
    reconcile_containers(&owned_state, cx, ContainerMode::Keep);
    // The saved tabs are given once the window's views and item copies
    // exist, also to a container a zoom keeps from being drawn; a tab that
    // has none yet waits for its container's first layout.
    let tabs = owned_state.borrow().tabs.clone();
    for tabs in tabs {
        // Fails only when the tab view has gone.
        tabs.update(cx, |tabs, cx| {
            if tabs.pending.is_some() {
                let nodes = tabs.shown(&owned_state.borrow(), cx, Emptiness::Ask);
                tabs.give_pending(&nodes, false);
            }
        })
        .ok();
    }
    state_changed(cx);
    side_bars::open_window(window, cx);
    let toast_layer = cx.new(|cx| yard_ui::ToastLayer::for_window(window, cx));
    if matches!(
        *cx.global::<SavedFiles>().startup_notice.borrow(),
        StartupNotice::Queued(_)
    ) {
        let window = window.window_handle();
        cx.defer(move |cx| {
            post_saved_files_warning(cx, window);
        });
    }
    let shell = cx.new(|cx| {
        let handle = cx.focus_handle();
        {
            let mut state = owned_state.borrow_mut();
            state.root_focus_handle = Some(handle.clone());
            state.shell = Some(cx.entity().downgrade());
        }
        let modal_layer = cx.new(|_| yard_ui::ModalLayer::new().with_focus_fallback(&handle));
        if window.focused(cx).is_none() {
            handle.focus(window, cx);
        }
        Shell {
            state: owned_state,
            _items: items,
            _bars: bars,
            _pages: pages,
            _menu_bar: menu_bar.clone(),
            handle,
            root,
            modal_layer,
            toast_layer,
            last_focused: None,
            _item_subscriptions: item_subscriptions,
            _session_bounds: cx.observe_window_bounds(window, |_, window, cx| {
                super::session::bounds_changed(window, cx);
            }),
            _release: cx.on_release(move |shell: &mut Shell, cx| {
                let _group = tracing::info_span!("window-close", window = id.as_u64()).entered();
                let pending = {
                    let mut state = shell.state.borrow_mut();
                    state.placement.fullscreen_target.set(None);
                    state.fullscreen_transition.take()
                };
                if let Some(pending) = pending {
                    pending.group.in_scope(|| {
                        tracing::debug!(result = "closed", "fullscreen request finished");
                    });
                }
                close_session_window(cx, id);
                cx.default_global::<Registry>().windows.remove(&id);
                cx.global::<Registry>()
                    .active_history
                    .borrow_mut()
                    .retain(|known| *known != id);
                shell._item_subscriptions.borrow_mut().clear();
                shell.root.take();
                let records = std::mem::take(&mut *shell.state.borrow().nodes.records.borrow_mut());
                for (node, runtime) in records {
                    if let Some(view) = runtime.view {
                        drop(view);
                        tracing::debug!(node = %node, "view dropped");
                    }
                }
                refresh_always_on_top_menus(cx, None);
            }),
            _activation: cx.observe_window_activation(window, |_, window, cx| {
                crate::background_jobs::window_activation_changed(window, cx);
                refresh_always_on_top_menus(cx, Some(window));
                if window.is_window_active() {
                    remember_active(cx.global::<Registry>(), window.window_handle().window_id());
                    if let Some(provider) = cx.try_global::<TitleMenuProvider>() {
                        (provider.window_activated)(window, cx);
                    }
                } else {
                    crate::menu_bar::disarm_alt_tap(window, cx);
                    side_bars::end_drag(window, cx);
                }
            }),
            _button_layout: window.observe_button_layout_changed(|window, _| window.refresh()),
            _drag_escape: cx.intercept_keystrokes(move |event, window, cx| {
                if event.keystroke.key == "escape"
                    && window.window_handle().window_id() == id
                    && state_of(id, cx)
                        .and_then(|state| state.borrow().tab_drag.as_ref()?.upgrade())
                        .is_some()
                    && cx.stop_active_drag(window)
                {
                    tracing::debug!("drag cancelled");
                    cx.stop_propagation();
                }
            }),
            _focus_lost: cx.on_focus_lost(window, |shell: &mut Shell, window, cx| {
                crate::menu_bar::disarm_alt_tap(window, cx);
                let _window_scope = window_scope(window, cx);
                let focus = shell.focus_target_on_loss(window, cx);
                focus.as_ref().unwrap_or(&shell.handle).focus(window, cx);
                shell.sync_focus(window, cx);
                window.on_next_frame(|window, _| window.refresh());
            }),
        }
    });
    drop(group);
    menu_bar.update(cx, WindowMenuBar::sync);
    shell
}

fn restore(state: &Rc<RefCell<WindowState>>, cx: &mut App, retired: &mut RetiredReplay) -> bool {
    state.borrow_mut().item_new_pending.clear();
    let Some(path) = layout_path(cx.global::<Registry>(), &state.borrow()) else {
        return false;
    };
    let _group = tracing::info_span!("layout-restore", file = %path.display()).entered();
    let pending = cx
        .try_global::<LayoutFiles>()
        .and_then(|files| files.0.get(&path))
        .filter(|file| file.saves.pending())
        .map(|file| (*file.latest).clone());
    pending
        .or_else(|| read_layout_file(cx, &path))
        .is_some_and(|operations| apply_restored(state, cx, operations, retired))
}

fn read_layout_file(cx: &App, path: &Path) -> Option<Vec<Operation>> {
    let loaded = load_saved(path);
    record_saved_file(cx, path, &loaded);
    if loaded.status == LoadStatus::Missing {
        tracing::debug!("no saved layout");
    }
    loaded.value
}

// Ordinarily restore checks the file. If the host sets the path after
// opening the window, check it here so a save need not read it first.
fn check_open_layout_file(cx: &App) {
    let registry = cx.global::<Registry>();
    if let Some(path) = registry
        .windows
        .values()
        .filter_map(|record| record.state.upgrade())
        .find_map(|state| layout_path(registry, &state.borrow()))
    {
        check_layout_file(cx, &path);
    }
}

fn check_layout_file(cx: &App, path: &Path) {
    if !saved_file_checked(cx, path) {
        let _group = tracing::info_span!("layout-restore", file = %path.display()).entered();
        read_layout_file(cx, path);
    }
}

/// Keeps operations skipped on restore when startup leaves extensions off.
pub fn set_extensions_off(cx: &mut App, off: bool) {
    cx.default_global::<Registry>().extensions_off = off;
}

/// Applies saved operations to the window's layout, each checked by the
/// rules of a live one.
fn apply_restored(
    state: &Rc<RefCell<WindowState>>,
    cx: &mut App,
    operations: Vec<Operation>,
    retired: &mut RetiredReplay,
) -> bool {
    state.borrow().nodes.retry_failed(|_, _| true);
    let registry = cx.global::<Registry>();
    let mut applied = 0usize;
    let mut skipped = 0usize;
    let mut kept = 0usize;
    for operation in operations {
        let (op, node) = layout_operation(&operation);
        if retired.skip(&state.borrow(), &operation) {
            skipped += 1;
            continue;
        }
        let result = apply_replayed_operation(
            cx,
            &state.borrow(),
            saved_operation_extension(&operation),
            &operation,
            retired,
        );
        match result {
            Ok(_) => applied += 1,
            Err(reason) => {
                tracing::info!(op, node = node.as_str(), reason, "skipped");
                skipped += 1;
                if registry.extensions_off {
                    retired.end_retirement_for_add(&operation);
                    let mut state = state.borrow_mut();
                    let index = state.tree.borrow().user_layer().len();
                    state.kept_operations.push((index, operation));
                    kept += 1;
                }
            }
        }
    }
    tracing::debug!(applied, skipped, kept, "restored");
    applied > 0
}

fn saved_operation_extension(operation: &Operation) -> &str {
    match operation {
        Operation::Add { node, .. } => node.extension.as_str(),
        _ => "yard",
    }
}

fn filter_unshown_layer(
    cx: &App,
    window: &WindowState,
    layout: &str,
    operations: &[Operation],
) -> Vec<Operation> {
    // Validate operations against this layout's own tree without changing the shown layout.
    let mut state = WindowState::new(window.startup_tree.clone());
    state.extension_root.clone_from(&window.extension_root);
    state.default_fixed = window.default_fixed;
    let mut retired = RetiredReplay::default();
    if let Some(named) = cx.global::<Registry>().named_layouts.get(layout) {
        for operation in named
            .operations
            .iter()
            .filter_map(|operation| operation.as_ref().ok())
        {
            if !retired.rejects(state.tree.borrow().current(), operation) {
                // Expected refusal; apply_named_layout reports it as INFO "skipped" when shown.
                apply_replayed_operation(cx, &state, &named.extension, operation, &mut retired)
                    .ok();
            }
        }
    }
    state.tree.borrow_mut().set_default();
    let mut kept = Vec::new();
    for operation in operations {
        if retired.skip(&state, operation) {
            continue;
        }
        let result = apply_replayed_operation(
            cx,
            &state,
            saved_operation_extension(operation),
            operation,
            &mut retired,
        );
        // Preserve failures so the layer can try them when it is shown.
        if result.is_err() {
            retired.end_retirement_for_add(operation);
        }
        kept.push(operation.clone());
    }
    kept
}

fn apply_session_layer(
    state: &Rc<RefCell<WindowState>>,
    cx: &mut App,
    file: &Path,
    operations: Vec<Operation>,
    retired: &mut RetiredReplay,
) -> bool {
    let _group = tracing::info_span!("layout-restore", file = %file.display()).entered();
    apply_restored(state, cx, operations, retired)
}

/// Shows the session's named layout with its user layers in the window
/// being created, in place of the main window's files.
fn restore_session(
    state_handle: &Rc<RefCell<WindowState>>,
    cx: &mut App,
    saved: &SessionWindow,
) -> bool {
    state_handle.borrow_mut().item_new_pending.clear();
    let name = saved.layout.as_str();
    let named = if name == "yard.default" {
        None
    } else {
        let named = cx.global::<Registry>().named_layouts.get(name).cloned();
        if named.is_none() {
            tracing::info!(name, "no named layout");
        }
        named
    };
    let shown = if named.is_some() {
        name
    } else {
        "yard.default"
    };
    if state_handle.borrow().main {
        // The session supplies the layers, but the main window still saves standalone layouts.
        let registry = cx.global::<Registry>();
        for name in saved
            .layers
            .keys()
            .map(String::as_str)
            .chain([shown, "yard.default"])
        {
            if (name == "yard.default" || registry.named_layouts.contains_key(name))
                && let Some(path) = layout_file_for(registry, name)
            {
                check_layout_file(cx, &path);
            }
        }
    }
    {
        let mut layout_state = state_handle.borrow_mut();
        layout_state.saved_layers = saved
            .layers
            .iter()
            .filter(|(layout, _)| layout.as_str() != shown)
            .map(|(layout, operations)| {
                let _group =
                    tracing::info_span!("layout-restore", file = %saved.file.display(), layout)
                        .entered();
                let operations = filter_unshown_layer(cx, &layout_state, layout, operations);
                (layout.clone(), operations)
            })
            .collect();
        layout_state.shown_layout = shown.to_string().into();
        if shown != name && cx.global::<Registry>().extensions_off {
            layout_state.unavailable_layout = Some(name.to_string());
        }
        let mut given = saved.layers.keys().cloned().collect::<BTreeSet<_>>();
        given.insert(shown.to_string());
        layout_state.session_layers = Some((saved.file.clone(), given));
    }
    let mut retired = RetiredReplay::default();
    if let Some(named) = named {
        {
            let layout_state = state_handle.borrow();
            *layout_state.tree.borrow_mut() = Layers::new(layout_state.startup_tree.clone());
        }
        apply_named_layout(state_handle, cx, named, &mut retired);
        state_handle.borrow().tree.borrow_mut().set_default();
    }
    let operations = saved.layers.get(shown).cloned().unwrap_or_default();
    apply_session_layer(state_handle, cx, &saved.file, operations, &mut retired)
}

/// Why a node cannot be zoomed now, if it cannot: a node in the body, not
/// its root, shown, and with a view once the window's views exist.
fn zoom_refusal(state: &WindowState, id: &NodeId) -> Option<&'static str> {
    let layers = state.tree.borrow();
    let tree = layers.current();
    if component_of(tree, id).is_none() {
        Some("the node is not in the tree")
    } else if is_frame_node(id) {
        Some("the window's frame belongs to the shell")
    } else if !is_in_body(tree, id) {
        Some("only a node in the body can be zoomed")
    } else if state.extension_root.as_ref() == Some(id) {
        Some("the root already fills the body")
    } else if !is_shown(tree, id) {
        Some("the node is hidden or under a hidden node")
    } else if state.views_created && !state.nodes.has_view(id) {
        Some("the node has no view")
    } else {
        None
    }
}

/// Replaces the extension's starting zoom with the saved one, if the saved
/// node can be zoomed now, as `set_zoomed` allows.
fn give_zoom(state: &RefCell<WindowState>, given: Option<String>) {
    let Some(saved) = given else {
        state.borrow_mut().zoomed = None;
        return;
    };
    let node = NodeId::parse(&saved)
        .ok()
        .filter(|node| zoom_refusal(&state.borrow(), node).is_none());
    if let Some(node) = &node {
        tracing::debug!(node = %node, "zoom given");
    } else {
        tracing::debug!(node = %saved, "saved zoom not given");
    }
    state.borrow_mut().zoomed = node;
}

/// A zoom in or out by the user: save it soon. The starting zoom an
/// extension sets before any window opens is not saved for itself.
fn view_state_changed(state: &Rc<RefCell<WindowState>>, cx: &mut App) {
    if state.borrow().window_id().is_some() {
        state_changed(cx);
    }
}

pub(super) fn window_placement(window: &Window, cx: &App) -> Option<Rc<WindowPlacement>> {
    state_of(window.window_handle().window_id(), cx).map(|state| state.borrow().placement.clone())
}

struct FullscreenTransition {
    entering: bool,
    group: tracing::Span,
    poll: Option<gpui::Task<()>>,
}

/// Optional driver used by the dev window-options part to model asynchronous platforms.
pub(crate) struct FullscreenDriver(pub(crate) fn(&mut Window, &mut App));

impl Global for FullscreenDriver {}

pub(crate) struct AlwaysOnTopActions {
    pub state: fn(&Window, &App) -> Option<bool>,
    pub toggle: fn(&mut Window, &mut App),
}

impl Global for AlwaysOnTopActions {}

fn request_fullscreen(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(state) = state_of(id, cx) else {
        return;
    };
    let entering = !window.is_fullscreen();
    let group = tracing::info_span!("window-fullscreen", window = id.as_u64(), entering);
    let mut state = state.borrow_mut();
    if state.fullscreen_transition.is_some() {
        group.in_scope(|| tracing::debug!(result = "ignored", "fullscreen request finished"));
        return;
    }
    state.placement.capture(window);
    state.placement.fullscreen_target.set(Some(entering));
    state.fullscreen_transition = Some(FullscreenTransition {
        entering,
        group,
        poll: None,
    });
    drop(state);
    let drive = cx
        .try_global::<FullscreenDriver>()
        .filter(|_| cx.is_test())
        .map(|driver| driver.0)
        .unwrap_or(|window, _| window.toggle_fullscreen());
    start_fullscreen_transition(window, cx, drive);
}

pub(crate) fn start_fullscreen_transition(
    window: &mut Window,
    cx: &mut App,
    drive: impl FnOnce(&mut Window, &mut App),
) {
    let id = window.window_handle().window_id();
    let Some(state) = state_of(id, cx) else {
        return;
    };
    let Some(group) = state
        .borrow()
        .fullscreen_transition
        .as_ref()
        .map(|pending| pending.group.clone())
    else {
        return;
    };
    group.in_scope(|| drive(window, cx));
    if finish_fullscreen_transition(window, cx, false) {
        return;
    }
    let mut state = state.borrow_mut();
    let pending = state.fullscreen_transition.as_mut().unwrap();
    if pending.poll.is_some() {
        return;
    }

    // Some backends confirm asynchronously and may never confirm a refused request.
    const POLL_INTERVAL: Duration = Duration::from_millis(25);
    const TIMEOUT: Duration = Duration::from_secs(2);
    let deadline = cx.background_executor().now() + TIMEOUT;
    pending.poll = Some(window.spawn(cx, async move |cx| {
        async {
            let executor = cx.background_executor().clone();
            loop {
                let remaining = deadline.saturating_duration_since(executor.now());
                executor.timer(remaining.min(POLL_INTERVAL)).await;
                let timed_out = executor.now() >= deadline;
                let finished =
                    cx.update(|window, cx| finish_fullscreen_transition(window, cx, timed_out));
                if finished.unwrap_or(true) {
                    break;
                }
            }
        }
        .instrument(group)
        .await
    }));
}

fn finish_fullscreen_transition(window: &mut Window, cx: &mut App, timed_out: bool) -> bool {
    let Some(state) = state_of(window.window_handle().window_id(), cx) else {
        return true;
    };
    let mut state = state.borrow_mut();
    let Some(pending) = state.fullscreen_transition.as_ref() else {
        return true;
    };
    let result = if window.is_fullscreen() == pending.entering {
        if pending.entering {
            "entered"
        } else {
            "exited"
        }
    } else if timed_out {
        "unconfirmed"
    } else {
        return false;
    };
    let pending = state.fullscreen_transition.take().unwrap();
    let placement = state.placement.clone();
    placement.fullscreen_target.set(None);
    drop(state);
    pending.group.in_scope(|| {
        // A fullscreen state change can occur without a resize notification.
        if result != "unconfirmed" {
            placement.confirm_fullscreen(window, cx);
        }
        tracing::debug!(result, "fullscreen request finished");
    });
    true
}

/// The named layout a window shows and its user layer for each named
/// layout it has shown, as the session saves them.
pub(super) fn session_layers(
    cx: &App,
    id: gpui::WindowId,
) -> Option<(String, BTreeMap<String, Vec<Operation>>)> {
    let state_handle = state_of(id, cx)?;
    let (layout, layers) = {
        let state = state_handle.borrow();
        let layout = state.shown_layout.to_string();
        let mut layers = state.saved_layers.clone();
        layers.insert(layout.clone(), state.saved_user_layer());
        (state.unavailable_layout.clone().unwrap_or(layout), layers)
    };
    Some((layout, layers))
}

enum ViewDepth {
    Node,
    Subtree,
}

fn create_view(
    state: &Rc<RefCell<WindowState>>,
    node: &Node,
    parent: Option<(&NodeId, &ComponentId, &[SlotName], &SlotName)>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyView> {
    create_node(state, node, parent, ViewDepth::Subtree, window, cx)
}

fn create_node(
    state_handle: &Rc<RefCell<WindowState>>,
    node: &Node,
    parent: Option<(&NodeId, &ComponentId, &[SlotName], &SlotName)>,
    depth: ViewDepth,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyView> {
    let nodes = state_handle.borrow().nodes.clone();
    if parent.is_some_and(|(owner, _, _, slot)| {
        cx.global::<Registry>()
            .item_slots
            .contains_key(&(owner.clone(), slot.to_string()))
    }) || nodes
        .records
        .borrow()
        .get(&node.id)
        .is_some_and(|r| r.failed_view)
    {
        return None;
    }
    let kept = nodes.view(&node.id);
    let _group = kept.is_none().then(|| {
        tracing::info_span!(
            "component-create",
            node = %node.id,
            component = %node.component,
            extension = %node.extension,
        )
        .entered()
    });
    if let Some((_, component, declared, slot)) = parent
        && !declared.contains(slot)
    {
        nodes.entry(&node.id).failed_view = true;
        log::error!(
            "node {} is placed in slot {} not declared by parent component {}",
            node.id,
            slot,
            component
        );
        return None;
    }
    let (component, children, slots) = {
        let layout_state = state_handle.borrow();
        let registry = cx.default_global::<Registry>();
        let component = registry.components.get(&node.component).cloned();
        // A committed split creates each new container in its own operation.
        let children = match depth {
            ViewDepth::Node => Vec::new(),
            ViewDepth::Subtree => layout_state
                .tree
                .borrow()
                .current()
                .slots(&node.id)
                .map(|(slot, nodes)| (slot.clone(), nodes.to_vec()))
                .collect(),
        };
        let slots = Slots {
            node: node.id.clone(),
            tree: Rc::downgrade(&layout_state.tree),
            nodes: Rc::downgrade(&nodes),
            items: Rc::downgrade(&layout_state.item_children),
        };
        (component, children, slots)
    };
    let Some(component) = component else {
        nodes.entry(&node.id).failed_view = true;
        log::error!(
            "node {} names unregistered component {}",
            node.id,
            node.component
        );
        return None;
    };
    let created = kept.is_none();
    let view = kept.unwrap_or_else(|| {
        let focus = (!is_frame_node(&node.id)).then(|| {
            let focus = Rc::new(NodeFocus {
                handle: cx.focus_handle(),
                taken: Cell::new(false),
                clipped: Cell::new(false),
            });
            nodes.entry(&node.id).focus = Some(focus.clone());
            focus
        });
        let providers = cx
            .default_global::<Registry>()
            .providers
            .get(&node.component)
            .cloned()
            .unwrap_or_default();
        for provider in providers {
            let model = (provider.create)(&node.id, cx);
            let previous = nodes.entry(&node.id).contexts.insert(provider.model, model);
            drop(previous);
            tracing::debug!(node = %node.id, model = provider.name, "context created");
        }
        let view = (component.create)(node, slots.clone(), window, cx);
        restore_view_state(state_handle, node, &view, window, cx);
        let wrapped: AnyView = cx
            .new(|_| NodeView {
                node: node.id.clone(),
                focus,
                view,
                zone: None,
            })
            .into();

        let previous = nodes.entry(&node.id).view.replace(wrapped.clone());
        drop(previous);
        wrapped
    });
    for (slot, nodes) in children {
        for child in &nodes {
            let _view = create_view(
                state_handle,
                child,
                Some((&node.id, &node.component, &component.slots, &slot)),
                window,
                cx,
            );
        }
    }
    let created_children = || match depth {
        ViewDepth::Node => 0,
        ViewDepth::Subtree => slots.views("children").len(),
    };
    if created
        && let Some(axis) = match node.component.as_str() {
            "yard.row" => Some("row"),
            "yard.column" => Some("column"),
            _ => None,
        }
    {
        tracing::debug!(axis, children = created_children(), "split created");
    }
    if created && node.component.as_str() == "yard.tabs" {
        tracing::debug!(tabs = created_children(), "tabs created");
    }
    Some(view)
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        tracing::trace!("rendering shell");
        let window_id = window.window_handle().window_id();
        let zoomed = {
            let layout_state = self.state.borrow();
            for node in layout_state.nodes.records.borrow_mut().values_mut() {
                node.laid_out = None;
            }
            layout_state.zoomed.clone()
        };
        if let Some(node) = zoomed
            && empty_in(cx, &self.state.borrow(), &node, Emptiness::Layout)
        {
            cx.defer_in(window, move |shell, window, cx| {
                let _window_scope = window_scope(window, cx);
                if shell.state.borrow().zoomed.as_ref() == Some(&node) {
                    tracing::debug!(node = %node, "zoomed node is empty");
                    zoom_out("yard", &shell.state, Some(window), cx);
                }
            });
        }
        cx.defer_in(window, |shell, window, cx| {
            pages::track_focus(window, cx);
            if !shell.modal_layer.read(cx).has_active_modal() {
                crate::menu_bar::track_focus(window, cx);
            }
            shell.sync_focus(window, cx);
        });
        window.set_rem_size(yard_ui::ui_font_size(cx));
        let action_handlers = cx
            .try_global::<Registry>()
            .map(|registry| registry.action_handlers.clone())
            .unwrap_or_default();
        let view = self.root.clone();
        let modal_layer = self.modal_layer.clone();
        let mut root = div();
        for attach in action_handlers {
            root = attach(root);
        }
        if let Some(provider) = cx.try_global::<TitleMenuProvider>() {
            root = (provider.attach_input)(root);
        }
        if let Some(routing) = cx.try_global::<ShellUndoRouting>() {
            root = (routing.attach)(root, &self.handle, window, cx);
        }
        let can_toggle_always_on_top =
            cx.try_global::<AlwaysOnTopActions>()
                .is_some_and(|actions| {
                    // AppKit revalidates menu commands against the window's action handlers.
                    !cfg!(target_os = "macos") || (actions.state)(window, cx).is_some()
                });
        let root = root
            .id("shell")
            .role(Role::Group)
            .key_context("Shell")
            .track_focus(&self.handle)
            .on_action(cx.listener(|shell, _: &FocusNext, window, cx| {
                shell.move_focus(true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FocusPrevious, window, cx| {
                shell.move_focus(false, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FocusToast, window, cx| {
                if !shell.modal_layer.read(cx).has_active_modal() {
                    shell
                        .toast_layer
                        .update(cx, |layer, cx| layer.focus_toast(window, cx));
                }
            }))
            .on_action(|_: &CopySystemInfo, window, cx| {
                system_info::copy(Some(window), cx);
            })
            .on_action(|_: &CopyFrameTiming, window, cx| frame_timing::copy(window, cx))
            .on_action(|_: &IncreaseInterfaceSize, _, cx| {
                yard_ui::change_interface_scale(cx, yard_ui::InterfaceScale::Increase);
            })
            .on_action(|_: &DecreaseInterfaceSize, _, cx| {
                yard_ui::change_interface_scale(cx, yard_ui::InterfaceScale::Decrease);
            })
            .on_action(|_: &ResetInterfaceSize, _, cx| {
                yard_ui::change_interface_scale(cx, yard_ui::InterfaceScale::Reset);
            })
            .on_action(|_: &ToggleThemeMode, _, cx| {
                yard_ui::toggle_theme_mode(cx);
            })
            .when(
                side_bars::side_bar_state_in(cx, window_id, SideBar::Left).is_some(),
                |root| {
                    root.on_action(|_: &ToggleLeftSideBar, window, cx| {
                        side_bars::toggle(cx, window, SideBar::Left)
                    })
                },
            )
            .when(
                side_bars::side_bar_state_in(cx, window_id, SideBar::Right).is_some(),
                |root| {
                    root.on_action(|_: &ToggleRightSideBar, window, cx| {
                        side_bars::toggle(cx, window, SideBar::Right)
                    })
                },
            )
            .on_action(
                cx.listener(|shell, _: &side_bars::FocusNextRegion, window, cx| {
                    if !shell.modal_layer.read(cx).has_active_modal() {
                        side_bars::cycle(true, window, cx, |window, cx| {
                            shell.sync_focus(window, cx)
                        });
                    }
                }),
            )
            .on_action(
                cx.listener(|shell, _: &side_bars::FocusPreviousRegion, window, cx| {
                    if !shell.modal_layer.read(cx).has_active_modal() {
                        side_bars::cycle(false, window, cx, |window, cx| {
                            shell.sync_focus(window, cx)
                        });
                    }
                }),
            )
            .on_action(|_: &CloseWindow, window, cx| request_window_close(window, cx))
            .on_action(|_: &ToggleFullScreen, window, cx| request_fullscreen(window, cx))
            .when(can_toggle_always_on_top, |root| {
                root.on_action(|_: &ToggleAlwaysOnTop, window, cx| {
                    (cx.global::<AlwaysOnTopActions>().toggle)(window, cx);
                })
            })
            .on_action(|_: &Minimize, window, cx| {
                let _group = tracing::info_span!(
                    "window-minimize",
                    window = window.window_handle().window_id().as_u64()
                )
                .entered();
                tracing::debug!("minimizing the window");
                if !cx.is_test() {
                    window.minimize_window();
                }
            })
            .on_action(|_: &Zoom, window, cx| {
                let _group = tracing::info_span!(
                    "window-zoom",
                    window = window.window_handle().window_id().as_u64()
                )
                .entered();
                tracing::debug!("zooming the window");
                if !cx.is_test() {
                    window.zoom_window();
                }
            })
            .map(root_layout_actions)
            .on_action(|_: &SelectNextPage, window, cx| pages::adjacent(window, cx, true))
            .on_action(|_: &SelectPreviousPage, window, cx| pages::adjacent(window, cx, false))
            .on_action(|_: &ClosePage, window, cx| pages::close_selected(window, cx))
            .on_action(|_: &CloseTab, window, cx| tab_close::close_selected(window, cx))
            .on_action(|_: &ReopenClosedTab, window, cx| tab_close::reopen(window, cx))
            .relative()
            .size_full()
            .grid()
            .grid_cols(1)
            .grid_rows(1)
            .font(yard_ui::ui_font(cx))
            .text_color(yard_ui::palette(cx).text)
            .on_drop::<DraggedNode>(|dragged, window, cx| {
                let _window_scope = window_scope(window, cx);
                refresh_after_drop(window);
                tracing::debug!(node = %dragged.node, "drop ignored");
            })
            .children(view)
            .child(self.toast_layer.clone())
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .on_action(move |_: &Dismiss, window, cx| {
                        let _window_scope = window_scope(window, cx);
                        modal_layer.update(cx, |layer, cx| {
                            layer.hide_modal(yard_ui::ModalHideReason::Escape, window, cx);
                        });
                    })
                    .child(self.modal_layer.clone()),
            )
            .child(yard_ui::render_menu_overlay(&self.handle, window, cx));
        // The window's frame, drawn by YARD on Linux, and its background.
        let caption_resize = side_bars::config(cx).joined_title();
        yard_ui::client_decorations_with_caption_resize(root, window, cx, caption_resize)
    }
}

pub(super) fn quit_after_saving(cx: &mut App) {
    crate::commit_saves(cx);
    tracing::debug!("quitting");
    pages::close_all_windows(cx);
    cx.quit();
}

/// Handles `yard::Quit` for the whole application.
pub fn handle_quit(cx: &mut App) {
    // TODO(close-guard-session-end): the Dock's Quit, logout, and shutdown end the application without running the close guards. Unblocked by a GPUI hook on each system (applicationShouldTerminate:, WM_QUERYENDSESSION, a session-end hook on Linux). See https://github.com/Riso-platform-factory/YARD/issues/17.
    // https://github.com/Riso-platform-factory/YARD/issues/17
    set_app_action_handler(cx, |_: &Quit, cx| {
        if let Some(hook) = cx.try_global::<CloseRequestHook>() {
            (hook.quit)(cx);
            return;
        }
        // Action dispatch still holds the active window until it returns.
        cx.defer(|cx| crate::prepare_to_quit(cx, quit_after_saving));
    });
}

/// Registers the application's handler for an action. The handler also receives
/// ordinary GPUI action dispatches when no window handler consumes the action.
///
/// A second registration for the same action type logs an error and leaves the
/// first handler in place. This also applies to built-in actions.
pub fn set_app_action_handler<A: Action>(cx: &mut App, handler: impl Fn(&A, &mut App) + 'static) {
    let handlers = &mut cx.default_global::<AppActionHandlers>().0;
    let Entry::Vacant(entry) = handlers.entry(TypeId::of::<A>()) else {
        log::error!("{} already has an application handler", A::name_for_type());
        return;
    };
    entry.insert(Rc::new(move |action, cx| {
        handler(
            action.as_any().downcast_ref::<A>().expect("action type"),
            cx,
        );
    }));
    cx.on_action(|action: &A, cx| dispatch_to_app_handler(cx, action));
    if TypeId::of::<A>() == TypeId::of::<OpenRecent>() && cx.has_global::<ApplicationMenus>() {
        publish_menus(cx, true);
        install_dock_menu(cx);
    }
}

fn dispatch_to_app_handler(cx: &mut App, action: &dyn Action) {
    let handler = cx
        .try_global::<AppActionHandlers>()
        .and_then(|handlers| handlers.0.get(&action.as_any().type_id()))
        .cloned();
    if let Some(handler) = handler {
        handler(action, cx);
    }
}

/// Dispatches through GPUI when its active window is live or absent. If the
/// active handle has closed, calls the handler set by `set_app_action_handler`.
pub fn dispatch_action(cx: &mut App, action: &dyn Action) {
    if cx
        .active_window()
        .is_some_and(|active| !cx.windows().contains(&active))
    {
        dispatch_to_app_handler(cx, action);
    } else {
        cx.dispatch_action(action);
    }
}

/// The shared File and Dock menu item for recent documents.
pub fn open_recent_menu_item(cx: &App) -> MenuItem {
    MenuItem::action(yard_i18n::t(cx, "yard_shell.recent.open"), OpenRecent)
}

fn has_open_recent_handler(cx: &App) -> bool {
    cx.try_global::<AppActionHandlers>()
        .is_some_and(|handlers| handlers.0.contains_key(&TypeId::of::<OpenRecent>()))
}

#[cfg(target_os = "macos")]
type DockMenuRecorder = Box<dyn Fn(&[MenuItem])>;

#[cfg(target_os = "macos")]
pub(crate) struct TestDockMenuRecorder(pub(crate) DockMenuRecorder);

#[cfg(target_os = "macos")]
impl Global for TestDockMenuRecorder {}

/// Installs the static recent documents item in the macOS Dock menu.
pub fn install_dock_menu(_cx: &mut App) {
    #[cfg(target_os = "macos")]
    {
        let cx = _cx;
        if !has_open_recent_handler(cx) {
            return;
        }
        let items = vec![open_recent_menu_item(cx)];
        if cx.is_test()
            && let Some(recorder) = cx.try_global::<TestDockMenuRecorder>()
        {
            (recorder.0)(&items);
            return;
        }
        cx.set_dock_menu(items);
    }
}

/// Sets the application's menus.
pub fn set_menus(cx: &mut App, menus: Vec<gpui::Menu>) {
    let menus: Rc<[Menu]> = menus.into();
    let has_always_on_top = menus
        .iter()
        .any(|menu| any_always_on_top_item(menu, |_| true));
    let state = if has_always_on_top {
        always_on_top_menu_state(cx, None)
    } else {
        AlwaysOnTopMenuState::Hidden
    };
    cx.set_global(ApplicationMenus {
        menus,
        has_always_on_top,
        state,
    });
    publish_menus(cx, true);
}

struct ApplicationMenus {
    menus: Rc<[Menu]>,
    has_always_on_top: bool,
    state: AlwaysOnTopMenuState,
}

impl Global for ApplicationMenus {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AlwaysOnTopMenuState {
    Hidden,
    Unavailable,
    Available(bool),
}

impl AlwaysOnTopMenuState {
    fn flags(self, disabled: bool) -> Option<(bool, bool)> {
        match self {
            Self::Hidden => None,
            Self::Unavailable => Some((false, true)),
            Self::Available(on) => Some((on, disabled)),
        }
    }
}

fn always_on_top_menu_state(cx: &mut App, current: Option<&Window>) -> AlwaysOnTopMenuState {
    use AlwaysOnTopMenuState::*;

    let Some(read) = cx
        .try_global::<AlwaysOnTopActions>()
        .map(|actions| actions.state)
    else {
        return Hidden;
    };
    let Some(active) = cx.active_window() else {
        return Unavailable;
    };
    if let Some(window) = current.filter(|window| window.window_handle() == active) {
        return read(window, cx).map_or(Unavailable, Available);
    }
    match active.update(cx, |_, window, cx| read(window, cx)) {
        Ok(state) => state.map_or(Unavailable, Available),
        Err(_) if cx.windows().contains(&active) => {
            // A menu change can come from inside an update of the active window.
            cx.defer(|cx| refresh_always_on_top_menus(cx, None));
            cx.try_global::<ApplicationMenus>()
                .map(|menus| menus.state)
                .filter(|state| *state != Hidden)
                .unwrap_or(Unavailable)
        }
        Err(_) => Unavailable,
    }
}

fn any_always_on_top_item(menu: &Menu, matches: impl Fn(bool) -> bool + Copy) -> bool {
    menu.items.iter().any(|item| match item {
        MenuItem::Submenu(menu) => any_always_on_top_item(menu, matches),
        MenuItem::Action {
            action, disabled, ..
        } if action.as_any().is::<ToggleAlwaysOnTop>() => matches(*disabled),
        _ => false,
    })
}

pub(crate) fn refresh_always_on_top_menus(cx: &mut App, current: Option<&Window>) {
    let Some(menus) = cx
        .try_global::<ApplicationMenus>()
        .filter(|menus| menus.has_always_on_top)
    else {
        return;
    };
    let previous = menus.state;
    let menus = menus.menus.clone();
    let state = always_on_top_menu_state(cx, current);
    if previous != state {
        cx.global_mut::<ApplicationMenus>().state = state;
        if menus.iter().any(|menu| {
            any_always_on_top_item(menu, |disabled| {
                previous.flags(disabled) != state.flags(disabled)
            })
        }) {
            publish_menus(cx, previous == AlwaysOnTopMenuState::Hidden);
        }
    }
}

fn publish_menus(cx: &mut App, drawn_changed: bool) {
    let ApplicationMenus { menus, state, .. } = cx.global::<ApplicationMenus>();
    let _group = tracing::info_span!("menus-set", count = menus.len()).entered();
    let state = *state;
    let menus = application_menus(cx)
        .iter()
        .cloned()
        .map(|menu| gpui_menu(menu, state))
        .collect::<Vec<_>>();
    for (index, menu) in menus.iter().enumerate() {
        tracing::debug!(index, items = menu.items.len(), "menu");
    }
    #[cfg(target_os = "macos")]
    let window_title = menus
        .iter()
        .any(|menu| menu.name == "Window")
        .then(|| yard_i18n::t(cx, "yard_shell.window"));
    cx.set_menus(menus);
    if drawn_changed && let Some(provider) = cx.try_global::<TitleMenuProvider>() {
        (provider.menus_changed)(application_menus(cx), cx);
    }
    cx.refresh_windows();
    #[cfg(target_os = "macos")]
    if let Some(title) = window_title.filter(|_| !cx.is_test()) {
        set_native_window_menu_title(&title);
    }
}

pub(crate) fn application_menus(cx: &App) -> Rc<[Menu]> {
    if let Some(menus) = cx.try_global::<ApplicationMenus>() {
        let show_always_on_top = menus.state != AlwaysOnTopMenuState::Hidden;
        let show_open_recent = has_open_recent_handler(cx);
        if show_always_on_top && show_open_recent {
            return menus.menus.clone();
        }
        // The drawn menu reads always-on-top state in its own window when it opens.
        return menus
            .menus
            .iter()
            .cloned()
            .map(|menu| filter_menu(menu, show_always_on_top, show_open_recent))
            .collect();
    }
    cx.get_menus().unwrap_or_default().into()
}

fn filter_menu(mut menu: Menu, show_always_on_top: bool, show_open_recent: bool) -> Menu {
    menu.items = menu
        .items
        .into_iter()
        .filter_map(|item| match item {
            MenuItem::Action { ref action, .. }
                if (!show_always_on_top && action.as_any().is::<ToggleAlwaysOnTop>())
                    || (!show_open_recent && action.as_any().is::<OpenRecent>()) =>
            {
                None
            }
            MenuItem::Submenu(menu) => Some(MenuItem::Submenu(filter_menu(
                menu,
                show_always_on_top,
                show_open_recent,
            ))),
            item => Some(item),
        })
        .collect();
    menu
}

fn gpui_menu(menu: Menu, state: AlwaysOnTopMenuState) -> Menu {
    fn label(name: SharedString) -> SharedString {
        #[cfg(target_os = "macos")]
        let name = yard_ui::MenuAccessKey::display_label(&name);
        name
    }
    Menu::new(label(menu.name))
        .disabled(menu.disabled)
        .items(menu.items.into_iter().filter_map(|item| {
            Some(match item {
                MenuItem::Action {
                    name,
                    action,
                    os_action,
                    checked,
                    disabled,
                } => {
                    let (checked, disabled) = if action.as_any().is::<ToggleAlwaysOnTop>() {
                        state.flags(disabled)?
                    } else {
                        (checked, disabled)
                    };
                    MenuItem::Action {
                        name: label(name),
                        action,
                        os_action,
                        checked,
                        disabled,
                    }
                }
                MenuItem::Submenu(menu) => MenuItem::Submenu(gpui_menu(menu, state)),
                MenuItem::SystemMenu(menu) => {
                    MenuItem::os_submenu(label(menu.name), menu.menu_type)
                }
                MenuItem::Separator => MenuItem::Separator,
            })
        }))
}

#[cfg(target_os = "macos")]
fn set_native_window_menu_title(title: &str) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;

    let Some(main_thread) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(main_thread);
    let (Some(main_menu), Some(window_menu)) = (app.mainMenu(), app.windowsMenu()) else {
        return;
    };
    // GPUI uses the English name to assign NSApplication.windowsMenu. Update the
    // native titles after GPUI has built the menu and recorded its original name.
    for index in 0..main_menu.numberOfItems() {
        if let Some(item) = main_menu.itemAtIndex(index)
            && item
                .submenu()
                .as_deref()
                .is_some_and(|menu| std::ptr::eq(menu, &*window_menu))
        {
            let title = NSString::from_str(title);
            item.setTitle(&title);
            window_menu.setTitle(&title);
            break;
        }
    }
}

/// Gives the shell the composition root's operation for opening another window.
pub fn set_window_opener(cx: &mut App, open: impl Fn(&mut App) + 'static) {
    cx.default_global::<Registry>().window_opener = Some(Rc::new(open));
}

fn new_window(cx: &mut App) {
    let group = tracing::info_span!("window-new");
    let _group = group.enter();
    let registry = cx.global_mut::<Registry>();
    if let Some(open) = registry.window_opener.clone() {
        // With no source window, reserve main placement in this update.
        if cx.windows().is_empty() {
            return open(cx);
        }
        let group = group.clone();
        let pending = crate::begin_window_open(cx);
        // GPUI can cascade only after the source window leaves the update stack.
        cx.defer(move |cx| {
            group.in_scope(|| open(cx));
            pending.settle(cx);
        });
    } else if !registry.warned_window_opener {
        registry.warned_window_opener = true;
        log::warn!("no window opener registered");
    } else {
        tracing::warn!("no window opener registered");
    }
}

/// Shows a failed New Window request in the active window, if one is open.
pub fn show_window_open_error(cx: &mut App) {
    if let Some(active) = cx.active_window() {
        // Fails only when the window has gone.
        active
            .update(cx, |_, window, cx| {
                let toast = yard_ui::Toast::localized(yard_ui::ToastKind::Error, |cx| {
                    yard_i18n::t(cx, "yard_shell.window_open_failed")
                });
                Extension::shell().show_toast(toast, window, cx);
            })
            .ok();
    }
}

/// Sets what the application does when its last window closes.
pub fn set_last_window_policy(cx: &mut App, policy: LastWindowPolicy) {
    let _group = tracing::info_span!("last-window-policy-set", ?policy).entered();
    let current = &mut cx.default_global::<Registry>().last_window_policy;
    if std::mem::replace(current, policy) == policy {
        tracing::trace!("unchanged");
    } else {
        tracing::debug!("changed");
    }
}

/// Returns the application's policy before applying extensions' requests.
pub fn last_window_policy(cx: &App) -> LastWindowPolicy {
    cx.try_global::<Registry>()
        .map_or(LastWindowPolicy::default(), |registry| {
            registry.last_window_policy
        })
}

/// Whether any extension needs the application to stay alive.
pub fn has_keep_alive(cx: &App) -> bool {
    cx.try_global::<Registry>()
        .is_some_and(|registry| !registry.keep_alive.is_empty())
}

/// Gives the shell the composition root's operation for reopening a window.
pub fn set_reopen_handler(cx: &mut App, reopen: impl Fn(&mut App) + 'static) {
    cx.default_global::<Registry>().reopen_handler = Some(Rc::new(reopen));
}

pub(crate) fn has_reopen_handler(cx: &App) -> bool {
    cx.try_global::<Registry>()
        .is_some_and(|registry| registry.reopen_handler.is_some())
}

/// Brings the application and its active or most recently active window forward,
/// reopening a window when none is open. Can be passed to `Extension::on_tray_activate`.
pub fn show_app(cx: &mut App) {
    // Tray action dispatch may still be updating the chosen window.
    cx.defer(|cx| {
        let (window, target) = window_activation::choose_window(cx);
        let target = if window.is_some() { target } else { "reopened" };
        let _group = tracing::info_span!("app-show", target).entered();
        cx.activate(true);
        if let Some(window) = window {
            if let Err(error) = window.update(cx, |_, window, cx| activate_window(window, cx)) {
                tracing::warn!(%error, "window activation failed");
                log::warn!("window activation failed: {error}");
            }
        } else {
            reopen(cx);
        }
        tracing::debug!("shown");
    });
}

/// Reopens a window when the application has no open windows.
pub fn reopen(cx: &mut App) {
    let windows = cx.windows().len();
    let _group = tracing::info_span!("app-reopen", windows).entered();
    if windows > 0 {
        tracing::debug!("window already open");
    } else if let Some(reopen) = cx
        .try_global::<Registry>()
        .and_then(|registry| registry.reopen_handler.clone())
    {
        reopen(cx);
    }
}

/// Names of compiled extensions, in registration order.
pub fn extension_names(cx: &App) -> Vec<String> {
    cx.global::<Registry>().extensions.keys().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_test_session(
        app: &mut gpui::TestAppContext,
        file: &Path,
        off: bool,
    ) -> (Extension, gpui::WindowHandle<Shell>) {
        let (host, pending) = app.update(|cx| {
            yard_ui::init(cx);
            let host = Extension::new(cx, "host").unwrap();
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "source", "yard.tabs", "root", "children");
            host.place(cx, "target", "yard.column", "root", "children");
            host.place(cx, "note", "yard.column", "source", "children");
            set_extensions_off(cx, off);
            if !off {
                let tour = Extension::new(cx, "tour").unwrap();
                tour.register(cx, "tour.card", &["body"], |_, _, _, cx| {
                    cx.new(|_| EmptyCard).into()
                });
                tour.place(cx, "card", "tour.card", "root", "children");
                tour.named_layout(cx, "tour.focus", |_| {});
            }
            let saved = crate::saved_session(cx, file);
            crate::track_session(cx, file.to_path_buf());
            let pending = cx.open_window(gpui::WindowOptions::default(), move |window, cx| {
                if let Some(saved) = &saved {
                    new_session_shell(window, cx, &saved[0])
                } else {
                    new_shell(window, cx)
                }
            });
            (host, pending)
        });
        settle_session(app);
        let window = futures::FutureExt::now_or_never(pending)
            .expect("session window opened")
            .unwrap();
        (host, window)
    }

    struct EmptyCard;

    impl Render for EmptyCard {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    fn settle_session(app: &mut gpui::TestAppContext) {
        app.run_until_parked();
        app.executor().advance_clock(Duration::from_millis(200));
        app.run_until_parked();
    }

    fn assert_location(cx: &App, node: &str, parent: &str, slot: &str) {
        let state = window_state(cx);
        let state = state.borrow();
        let tree = state.tree.borrow();
        let location = current_location(tree.current(), &NodeId::parse(node).unwrap())
            .map(|(parent, slot, _, _)| (parent.to_string(), slot.as_str().to_owned()));
        assert_eq!(
            location,
            Some((parent.to_owned(), slot.to_owned())),
            "{node}"
        );
    }

    #[gpui::test]
    fn split_uses_fresh_ids_when_a_restored_add_is_kept(cx: &mut gpui::TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("session.json");

        let mut app = cx.new_app();
        let (host, window) = open_test_session(&mut app, &file, false);
        window
            .update(&mut app, |_, window, cx| {
                host.add(window, cx, "split-1", "yard.row", "card", "body");
                host.add(window, cx, "tabs-1", "yard.tabs", "split-1", "children");
                assert_location(cx, "split-1", "card", "body");
            })
            .unwrap();
        settle_session(&mut app);
        app.quit();

        let mut app = cx.new_app();
        let (_, window) = open_test_session(&mut app, &file, true);
        window
            .update(&mut app, |_, window, cx| {
                split_on_drop(
                    cx,
                    window,
                    &NodeId::parse("note").unwrap(),
                    &NodeId::parse("target").unwrap(),
                    DropZone::Top,
                );
                assert_location(cx, "split-2", "root", "children");
                assert_location(cx, "tabs-2", "split-2", "children");
                assert_location(cx, "note", "tabs-2", "children");
            })
            .unwrap();
        settle_session(&mut app);
        app.quit();

        let mut app = cx.new_app();
        let (_, window) = open_test_session(&mut app, &file, false);
        window
            .update(&mut app, |_, _, cx| {
                assert_location(cx, "split-1", "card", "body");
                assert_location(cx, "tabs-1", "split-1", "children");
                assert_location(cx, "split-2", "root", "children");
                assert_location(cx, "tabs-2", "split-2", "children");
                assert_location(cx, "note", "tabs-2", "children");
                assert_location(cx, "target", "split-2", "children");
            })
            .unwrap();
        app.quit();
    }

    #[gpui::test]
    fn explicitly_showing_default_saves_it_instead_of_the_unavailable_layout(
        cx: &mut gpui::TestAppContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("session.json");

        let mut app = cx.new_app();
        let (host, window) = open_test_session(&mut app, &file, false);
        window
            .update(&mut app, |_, window, cx| {
                host.show_layout(window, cx, "tour.focus")
            })
            .unwrap();
        settle_session(&mut app);
        app.quit();

        let mut app = cx.new_app();
        let (host, window) = open_test_session(&mut app, &file, true);
        app.read(|cx| {
            assert_eq!(
                crate::saved_session(cx, &file).unwrap()[0].layout,
                "tour.focus"
            )
        });
        window
            .update(&mut app, |_, window, cx| {
                assert_eq!(shown_layout(cx, window), "yard.default");
                host.show_layout(window, cx, "yard.default");
            })
            .unwrap();
        settle_session(&mut app);
        app.read(|cx| {
            assert_eq!(
                crate::saved_session(cx, &file).unwrap()[0].layout,
                "yard.default"
            )
        });
        app.quit();
    }

    #[test]
    fn saved_layer_interleaves_kept_operations_before_new_edits() {
        let root = Node {
            id: NodeId::parse("root").unwrap(),
            component: ComponentId::parse("yard.row").unwrap(),
            extension: "yard".into(),
            props: Props::new(),
        };
        let edit = |node: &str, hidden| Operation::SetHidden {
            node: NodeId::parse(node).unwrap(),
            hidden,
        };
        let add = Operation::Add {
            node: Node {
                id: NodeId::parse("child").unwrap(),
                ..root.clone()
            },
            parent: root.id.clone(),
            slot: SlotName::parse("children").unwrap(),
            at: Position::Last,
        };
        let mut tree = Tree::default();
        tree.place_root(root).unwrap();
        let mut state = WindowState::new(tree);
        let before = edit("missing-before", true);
        let between = edit("missing-between", true);
        let last = edit("child", true);
        state.tree.borrow_mut().apply(add.clone()).unwrap();
        state.tree.borrow_mut().apply(last.clone()).unwrap();
        state.kept_operations = vec![(0, before.clone()), (1, between.clone())];

        assert_eq!(state.saved_user_layer(), [before, add, between, last]);
    }
}
