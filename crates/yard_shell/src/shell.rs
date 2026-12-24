//! Component factories and the root view kept by the main window.

use super::session::SessionWindow;
use super::window_bounds::WindowPlacement;

#[cfg(any(debug_assertions, feature = "test-support"))]
mod debug;
#[cfg(any(debug_assertions, feature = "test-support"))]
pub use debug::{debug_drop_target_searches, debug_main_landmark_label};

pub(super) mod items;
pub use items::{Bar, Click, End, Item, PopupView, Side};
pub(super) mod pages;
pub use pages::{
    Page, PageBars, PageClose, Tab, Tabs, Zone, open_pages, page_is_visible, set_startup_pages,
};
pub(super) mod side_bars;
pub use side_bars::*;
pub use yard_ui::text_input::history_actions::{Redo, Undo};

gpui::actions!(
    yard,
    [
        ToggleZoom,
        Hide,
        SelectNextTab,
        SelectPreviousTab,
        FocusLeft,
        FocusRight,
        FocusUp,
        FocusDown,
        FocusNext,
        FocusPrevious,
        FocusToast,
        NewWindow
    ]
);

gpui::actions!(
    yard,
    [Dismiss, SelectNextPage, SelectPreviousPage, ClosePage]
);
gpui::actions!(yard, [Quit]);
gpui::actions!(yard, [OpenRecent]);
gpui::actions!(yard, [Minimize, Zoom, ToggleFullScreen, ToggleAlwaysOnTop]);
#[cfg(target_os = "macos")]
gpui::actions!(yard, [HideApp, HideOthers, ShowAll]);
use gpui::{
    A11ySubtreeBuilder, AccessibleAction, Action, Along, AnyEntity, AnyView, App, AppContext, Axis,
    Bounds, Context, DefiniteLength, Div, Element, ElementId, Entity, FocusHandle, Global,
    GlobalElementId, InspectorElementId, InteractiveElement, IntoElement,
    KeyBindingContextPredicate, LayoutId, Menu, MenuItem, OwnedMenu, OwnedMenuItem, ParentElement,
    Pixels, Point, Rems, Render, Role, ScrollEvent, ScrollHandle, SharedString, Size, Stateful,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, canvas, div,
    prelude::FluentBuilder,
};
use std::{
    any::{Any, TypeId, type_name},
    cell::{Cell, OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tracing::Instrument as _;
use yard_layout::Layers;
use yard_layout::{Applied, ComponentId, Node, NodeId, Operation, Position, Props, SlotName, Tree};
use yard_layout::{encode, load_saved};
use yard_migrate::{LoadStatus, Loaded};
use yard_paths::write_atomic;
use yard_state::{self as state_format, SavedNode, WindowStates};
use yard_state::{StoreValues, encode_store, load_store};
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

type LayoutObserver = Rc<dyn Fn(&mut App)>;
type LayoutObservers = Rc<RefCell<BTreeMap<u64, LayoutObserver>>>;

/// Returns the body layout, including hidden nodes and item-slot copies.
pub fn inspect(cx: &App) -> Vec<NodeInfo> {
    if no_window(cx) {
        tracing::info!("no window");
        return Vec::new();
    }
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
                    if let Some(copy) = layout_state.copies.get(id) {
                        visit(layout_state, tree, copy, depth + 1, Some(slot), out);
                    }
                }
            }
        }
    }
    let mut nodes = Vec::new();
    if cx.try_global::<Registry>().is_some() {
        let state_handle = window_state(cx);
        let layout_state = state_handle.borrow();
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let root = &layout_state.extension_root;
        if let Some(root) = root.as_ref().and_then(|id| node_of(tree, id)) {
            visit(&layout_state, tree, root, 0, None, &mut nodes);
        }
    }
    tracing::trace!(nodes = nodes.len(), "layout inspected");
    nodes
}

/// Observes completed layout changes until the subscription is dropped.
pub fn observe_layout(cx: &mut App, f: impl Fn(&mut App) + 'static) -> Subscription {
    let registry = cx.default_global::<Registry>();
    let id = registry.next_layout_observer;
    registry.next_layout_observer += 1;
    registry
        .layout_observers
        .borrow_mut()
        .insert(id, Rc::new(f));
    let observers = Rc::downgrade(&registry.layout_observers);
    Subscription::new(move || {
        if let Some(observers) = observers.upgrade() {
            observers.borrow_mut().remove(&id);
        }
    })
}

fn notify_layout(cx: &mut App) {
    let observers = cx.global::<Registry>().layout_observers.clone();
    let ids = observers.borrow().keys().copied().collect::<Vec<_>>();
    if ids.is_empty() {
        return;
    }
    tracing::debug!(count = ids.len(), "layout observers");
    // Observer work may target another window; finish this operation's groups first.
    cx.defer(move |cx| {
        for id in ids {
            let callback = observers.borrow().get(&id).cloned();
            if let Some(callback) = callback {
                let registry = cx.global::<Registry>();
                let owner = registry.owner.clone();
                let previous = owner.replace(None);
                let logged = registry.logged_window.clone();
                let previous_logged = logged.replace(None);
                let _restore_owner = WindowScope {
                    owner,
                    previous,
                    _span: None,
                    logged: Some((logged, previous_logged)),
                };
                callback(cx);
            }
        }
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
    tracing::debug!("named layout files set");
}

/// Returns the layout shown by the window.
pub fn shown_layout(cx: &App, window: &Window) -> SharedString {
    let _window_scope = window_context(window, cx);
    if no_window(cx) {
        tracing::info!("no window");
        return "yard.default".into();
    }
    try_window_state(cx).map_or_else(
        || "yard.default".into(),
        |state_handle| {
            let layout_state = state_handle.borrow();
            layout_state.shown_layout.clone()
        },
    )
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
                "the bars take only items"
            }
            _ => "window layout anchor removed",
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
    shell_rule_error(extension, cx, state, operation)?;
    let applied = state
        .tree
        .borrow_mut()
        .apply(operation.clone())
        .map_err(|error| error.to_string())?;
    retired.end_retirement_for_add(operation);
    Ok(applied)
}

fn apply_named_layout(cx: &mut App, named: NamedLayout, retired: &mut RetiredReplay) {
    let state = window_state(cx);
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
struct StateRegistration {
    view_type: TypeId,
    save: fn(&AnyView, &App) -> serde_json::Value,
    restore: fn(&AnyView, serde_json::Value, &mut Window, &mut App),
}

type TitleReader = Rc<dyn Fn(&AnyView, &App) -> Option<(SharedString, Option<yard_ui::IconName>)>>;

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

type ViewMap = BTreeMap<NodeId, AnyView>;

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
    let mut current = id.clone();
    while let Some((parent, _, _, _)) = current_location(tree, &current) {
        if parent.as_str() == "body" {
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

struct WindowFrame {
    slots: Slots,
    focus: [FocusHandle; 6],
}

impl Render for WindowFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _scope = window_context(window, cx);
        side_bars::prepare_window(window, cx, self.focus.clone());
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
            let page = pages::top(cx, window.window_handle().window_id())
                .and_then(|_| pages::title(cx, window.window_handle().window_id()));
            match (page, window_state(cx).borrow().extension_root.clone()) {
                (Some(title), _) => body.aria_label(title),
                // A single main landmark needs no name when its content has no title.
                (None, Some(root))
                    if node_title(&root, cx).is_none_or(|(title, _)| title.is_empty()) =>
                {
                    body.aria_label(effective_window_title(window, cx).unwrap_or_default())
                }
                (None, Some(root)) => body.aria_label(tab_title(&root, cx).0),
                (None, None) => {
                    body.aria_label(effective_window_title(window, cx).unwrap_or_default())
                }
            }
        })
        .map(|body| {
            #[cfg(any(debug_assertions, feature = "test-support"))]
            let body = {
                // Read the actual label assigned above, rather than resolving a second title.
                let mut node = gpui::accesskit::Node::new(Role::Main);
                body.write_a11y_info(&mut node);
                let label = node.label().map(SharedString::from);
                body.child(
                    canvas(
                        |_, _, _| (),
                        move |_, _, window, _| {
                            debug::record(label.clone(), window);
                        },
                    )
                    .absolute()
                    .size_full(),
                )
            };
            body
        })
        .children(self.slots.views("body"));
        let body = yard_ui::production_a11y_element(body.into_element(), |_, _, _, _| Vec::new());
        let title = region(0, yard_ui::v_flex().w_full().flex_none())
            .child(keep_focus(yard_ui::v_flex().w_full()).children(self.slots.views("title_bar")));
        let status = region(5, yard_ui::v_flex().w_full().flex_none())
            .child(keep_focus(yard_ui::v_flex().w_full()).children(self.slots.views("status_bar")));
        let activity = side_bars::activity(cx).map(|activity| {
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
            .children(items::popup(window, cx))
    }
}

pub(crate) struct ShellUndoRouting {
    pub attach: fn(gpui::Div, &FocusHandle, &Window, &mut App) -> gpui::Div,
}

impl gpui::Global for ShellUndoRouting {}

pub(crate) struct TitleMenuProvider {
    pub attach: fn(yard_ui::TitleBar, &Window, &mut App) -> yard_ui::TitleBar,
    pub attach_input: fn(gpui::Div) -> gpui::Div,
    pub menus_changed: fn(Rc<[gpui::OwnedMenu]>, &mut App),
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
        let mut left = items::elements(cx, Bar::Title(Side::Left));
        let mut center = items::elements(cx, Bar::Title(Side::Center));
        let right = items::elements(cx, Bar::Title(Side::Right));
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
            .window_groups(segments, config.title == Meet::Joined);
        if let Some(provider) = cx.try_global::<TitleMenuProvider>() {
            bar = (provider.attach)(bar, window, cx);
        }
        for item in left {
            bar = bar.left(item);
        }
        if let Some(toggle) = side_bars::toggle_control(cx, SideBar::Left) {
            bar = bar.left(toggle);
        }
        for icon in side_bars::icons(cx, SideBar::Left, ViewIcons::TitleBar) {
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
        for icon in side_bars::icons(cx, SideBar::Right, ViewIcons::TitleBar) {
            bar = bar.right(yard_ui::production_a11y_element(icon, |_, _, _, _| {
                Vec::new()
            }));
        }
        for item in right {
            bar = bar.right(item);
        }
        if let Some(toggle) = side_bars::toggle_control(cx, SideBar::Right) {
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
}

impl Render for StatusBarFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        let mut left = items::elements(cx, Bar::Status(Side::Left));
        let mut center = items::elements(cx, Bar::Status(Side::Center));
        let right = items::elements(cx, Bar::Status(Side::Right));
        let claim = pages::claim(cx, window.window_handle().window_id(), false);
        if left.is_empty() && center.is_empty() && right.is_empty() && claim.is_none() {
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
        for item in right {
            bar = bar.right(item);
        }
        div()
            .debug_selector(|| "yard-status-bar".into())
            .child(bar)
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
                        let _ =
                            handle.update(cx, |_, window, cx| pages::run_transition(window, cx));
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
                .track_focus(&container)
                .tab_index(0)
                .tab_group()
                .on_any_mouse_down(|_, window, _| window.prevent_default())
                .child(page)
                .children(transition)
                .into_any_element();
        }
        let zoomed_view = try_window_state(cx).and_then(|state_handle| {
            let state = state_handle.borrow();
            let node = state.zoomed.as_ref()?;
            state.views.borrow().get(node).cloned()
        });
        let views = match zoomed_view {
            Some(view) => vec![view],
            None => self.slots.views("children"),
        };
        div()
            .size_full()
            .grid()
            .grid_cols(1)
            .grid_rows(1)
            .children(views)
            .children(transition)
            .into_any_element()
    }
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
        let state = try_window_state(cx).map_or(Err(ToggleProblem::Missing), |state_handle| {
            let layout_state = state_handle.borrow();
            toggle_target(layout_state.tree.borrow().current(), &self.node, &target)
        });
        let toggled = match state {
            Ok(hidden) => !hidden && !empty_now(cx, &target, Emptiness::Ask),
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
            .unwrap_or_else(|| tab_title(&target, cx).0);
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
                click_toggle(cx, &toggle)
            })
            .into_any_element()
    }
}

/// Shows a toggle's node when it is hidden, first hiding the other shown
/// nodes of its slot with `alone`, and hides it when it is shown.
fn click_toggle(cx: &mut App, toggle: &NodeId) {
    let _window_scope = selected_scope(cx);
    let Some((target, alone, hidden, others)) = (|| {
        let state_handle = window_state(cx);
        let layout_state = state_handle.borrow();
        let props = layout_state
            .views
            .borrow()
            .get(toggle)?
            .clone()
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
        run_op("yard", None, cx, "hide", other.as_str(), |_, node| {
            Ok(Operation::SetHidden { node, hidden: true })
        });
    }
    let op = if hidden { "show" } else { "hide" };
    run_op("yard", None, cx, op, target.as_str(), |_, node| {
        Ok(Operation::SetHidden {
            node,
            hidden: !hidden,
        })
    });
}

struct NodeFocus {
    handle: FocusHandle,
    taken: Cell<bool>,
    clipped: Cell<bool>,
}

struct NodeView {
    node: NodeId,
    focus: Option<Rc<NodeFocus>>,
    view: AnyView,
    zone: Option<DropZone>,
}

impl NodeView {
    fn set_drop_zone(&mut self, zone: Option<DropZone>, cx: &mut Context<Self>) {
        if self.zone != zone {
            self.zone = zone;
            let target = drop_target_name(cx, &self.node);
            tracing::trace!(target = %target, zone = zone.map_or("none", DropZone::name), "drop zone");
            cx.notify();
        }
    }
}

impl Render for NodeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        let node = self.node.clone();
        let (in_bar, in_title, content_tab_group) =
            try_window_state(cx).map_or((false, false, false), |state| {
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
            container
                .when(content_tab_group, |container| container.tab_group())
                .on_action(cx.listener(|view, _: &ToggleZoom, window, cx| {
                    let _window_scope = window_scope(window, cx);
                    layout_action(LayoutAction::ToggleZoom, Some(&view.node), window, cx);
                }))
                .on_action(cx.listener(|view, _: &Hide, window, cx| {
                    let _window_scope = window_scope(window, cx);
                    layout_action(LayoutAction::Hide, Some(&view.node), window, cx);
                }))
                .on_action(cx.listener(|view, _: &SelectNextTab, window, cx| {
                    let _window_scope = window_scope(window, cx);
                    layout_action(LayoutAction::SelectNextTab, Some(&view.node), window, cx);
                }))
                .on_action(cx.listener(|view, _: &FocusLeft, window, cx| {
                    let _window_scope = window_scope(window, cx);
                    layout_action(LayoutAction::FocusLeft, Some(&view.node), window, cx);
                }))
                .on_action(cx.listener(|view, _: &FocusRight, window, cx| {
                    let _window_scope = window_scope(window, cx);
                    layout_action(LayoutAction::FocusRight, Some(&view.node), window, cx);
                }))
                .on_action(cx.listener(|view, _: &FocusUp, window, cx| {
                    let _window_scope = window_scope(window, cx);
                    layout_action(LayoutAction::FocusUp, Some(&view.node), window, cx);
                }))
                .on_action(cx.listener(|view, _: &FocusDown, window, cx| {
                    let _window_scope = window_scope(window, cx);
                    layout_action(LayoutAction::FocusDown, Some(&view.node), window, cx);
                }))
                .on_action(cx.listener(|view, _: &SelectPreviousTab, window, cx| {
                    let _window_scope = window_scope(window, cx);
                    layout_action(
                        LayoutAction::SelectPreviousTab,
                        Some(&view.node),
                        window,
                        cx,
                    );
                }))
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
                let _window_scope = window_context(window, cx);
                let position = event.event.position;
                let Some(zone) = zone_at(event.bounds, position) else {
                    view.set_drop_zone(None, cx);
                    return;
                };
                let next = drop_target_at(cx, position)
                    .filter(|target| target == &view.node)
                    .map(|_| zone);
                view.set_drop_zone(next, cx);
            },
        ));
        if let Some(zone) = self.zone {
            container = container.on_drop::<DraggedNode>(cx.listener(
                move |view, dragged: &DraggedNode, window, cx| {
                    let _window_scope = window_scope(window, cx);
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
                        let _window_scope = window_context(window, cx);
                        window_state(cx)
                            .borrow_mut()
                            .bounds
                            .insert(node.clone(), bounds);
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
                    .map(|zone| zone_overlay(zone, yard_ui::palette(cx).drop_target)),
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

impl IntoElement for NodeElement {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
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
    tree: Rc<RefCell<Layers>>,
    views: Rc<RefCell<ViewMap>>,
    items: Rc<RefCell<ItemChildren>>,
}

impl Slots {
    pub fn nodes(&self, slot: &str) -> Vec<NodeId> {
        let layers = self.tree.borrow();
        let tree = layers.current();
        let views = self.views.borrow();
        slot_nodes(tree, &self.items.borrow(), &self.node, slot)
            .into_iter()
            .filter(|node| !hidden(tree, node) && views.contains_key(node))
            .collect()
    }

    pub fn views(&self, slot: &str) -> Vec<AnyView> {
        self.nodes(slot)
            .iter()
            .filter_map(|node| self.views.borrow().get(node).cloned())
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

struct Registry {
    catalogs_registered: bool,
    layout_observers: LayoutObservers,
    next_layout_observer: u64,
    extensions: BTreeMap<String, usize>,
    http_client_slot: OnceCell<Box<dyn Any>>,
    extensions_off: bool,
    urls: UrlRouting,
    files: FileRouting,
    components: BTreeMap<ComponentId, Component>,
    action_handlers: Vec<ActionHandler>,
    states: BTreeMap<ComponentId, StateRegistration>,
    titles: BTreeMap<ComponentId, TitleReader>,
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
    windows: BTreeMap<gpui::WindowId, Weak<RefCell<WindowState>>>,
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

struct WindowState {
    own_title: Option<SharedString>,
    placement: Rc<WindowPlacement>,
    fullscreen_transition: Option<FullscreenTransition>,
    fullscreen_confirmed: bool,
    pending_states: WindowStates,
    state_errors: RefCell<BTreeSet<NodeId>>,
    main: bool,
    named_nodes: BTreeSet<NodeId>,
    item_states: BTreeMap<(NodeId, String), ItemState>,
    item_children: Rc<RefCell<ItemChildren>>,
    item_window: Option<ItemWindow>,
    item_group: Option<ItemGroup>,
    item_group_serial: u64,
    item_new_pending: BTreeSet<NodeId>,
    failed_views: BTreeSet<NodeId>,
    copies: BTreeMap<NodeId, Node>,
    contexts: BTreeMap<NodeId, BTreeMap<TypeId, AnyEntity>>,
    title_errors: RefCell<BTreeSet<NodeId>>,
    empty_errors: RefCell<BTreeSet<NodeId>>,
    emptiness: RefCell<BTreeMap<NodeId, bool>>,
    laid_out: RefCell<BTreeMap<NodeId, (bool, bool)>>,
    tree: Rc<RefCell<Layers>>,
    views: Rc<RefCell<ViewMap>>,
    tellers: BTreeMap<NodeId, Teller>,
    focus_handles: BTreeMap<NodeId, Rc<NodeFocus>>,
    bounds: BTreeMap<NodeId, Bounds<Pixels>>,
    root_focus_handle: Option<FocusHandle>,
    splits: Vec<WeakEntity<Split>>,
    tabs: Vec<WeakEntity<TabsView>>,
    tab_drag: Option<WeakEntity<DraggedNode>>,
    extension_root: Option<NodeId>,
    zoomed: Option<NodeId>,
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
    splitting: bool,
    cycle_drop: Option<NodeId>,
    /// The zoom saved at the last run, given once the window's views exist:
    /// `Some(None)` is a saved `null`.
    given_zoom: Option<Option<String>>,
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
                    create: Rc::new(move |node, slots, _, cx| {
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

                        let state_handle = window_state(cx);
                        let mut layout_state = state_handle.borrow_mut();
                        layout_state.splits.push(split.downgrade());
                        let weak = split.downgrade();
                        let tell_node = node.id.clone();
                        let tell_component = node.component.clone();
                        let teller: Teller = Rc::new(move |props, cx| {
                            let Some(split) = weak.upgrade() else {
                                return;
                            };
                            let (shares, sizes) = read_sizes(&tell_node, &tell_component, props);
                            split.update(cx, |split, cx| {
                                split.set_sizes(shares, sizes, cx);
                                cx.notify();
                            });
                            tracing::debug!(node = %tell_node, "view told");
                        });
                        layout_state.tellers.insert(node.id.clone(), teller);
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
                create: Rc::new(|node, slots, _, cx| {
                    let tabs = cx.new(|_| TabsView {
                        node: node.id.clone(),
                        slots,
                        selected: None,
                        reselect: false,
                        bar_bounds: None,
                        scroll: ScrollHandle::new(),
                        scrolled_to: None,
                        seen_offset: Point::default(),
                        pending: None,
                    });
                    window_state(cx).borrow_mut().tabs.push(tabs.downgrade());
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
                create: Rc::new(|_, slots, _, cx| {
                    cx.new(|cx| WindowFrame {
                        slots,
                        focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(false)),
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
                create: Rc::new(|node, _, _, cx| {
                    cx.new(|_| TitleBarFrame {
                        node: node.id.clone(),
                    })
                    .into()
                }),
            },
        );
        components.insert(
            ComponentId::parse("yard.body").unwrap(),
            Component {
                slots: vec![SlotName::parse("children").unwrap()],
                create: Rc::new(|_, slots, _, cx| cx.new(|_| BodyFrame { slots }).into()),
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
                create: Rc::new(|node, _, _, cx| {
                    cx.new(|_| StatusBarFrame {
                        node: node.id.clone(),
                    })
                    .into()
                }),
            },
        );
        components.insert(
            ComponentId::parse("yard.toggle").unwrap(),
            Component {
                slots: Vec::new(),
                create: Rc::new(|node, _, _, cx| {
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
                    window_state(cx)
                        .borrow_mut()
                        .tellers
                        .insert(node.id.clone(), teller);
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
                let _ = tree.place_root(Node {
                    id: window_id.clone(),
                    component: ComponentId::parse("yard.window").unwrap(),
                    extension: "yard".into(),
                    props: Props::new(),
                });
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
                let _ = tree.place(
                    Node {
                        id: NodeId::parse("title_bar").unwrap(),
                        component: ComponentId::parse("yard.title_bar").unwrap(),
                        extension: "yard".into(),
                        props: Props::new(),
                    },
                    &window_id,
                    SlotName::parse("title_bar").unwrap(),
                );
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
                let _ = tree.place(
                    Node {
                        id: NodeId::parse("body").unwrap(),
                        component: ComponentId::parse("yard.body").unwrap(),
                        extension: "yard".into(),
                        props: Props::new(),
                    },
                    &window_id,
                    SlotName::parse("body").unwrap(),
                );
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
                let _ = tree.place(
                    Node {
                        id: NodeId::parse("status_bar").unwrap(),
                        component: ComponentId::parse("yard.status_bar").unwrap(),
                        extension: "yard".into(),
                        props: Props::new(),
                    },
                    &window_id,
                    SlotName::parse("status_bar").unwrap(),
                );
            }
        }
        Self {
            catalogs_registered: false,
            layout_observers: Rc::default(),
            next_layout_observer: 0,
            extensions: BTreeMap::new(),
            http_client_slot: OnceCell::new(),
            extensions_off: false,
            urls: UrlRouting::default(),
            files: FileRouting::default(),
            components,
            action_handlers: Vec::new(),
            states: BTreeMap::new(),
            titles: BTreeMap::new(),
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
    /// Return the view so the caller can drop it after releasing the window state.
    fn forget_node(&mut self, id: &NodeId) -> Option<AnyView> {
        self.focus_handles.remove(id);
        self.bounds.remove(id);
        self.tellers.remove(id);
        self.contexts.remove(id);
        self.emptiness.get_mut().remove(id);
        self.empty_errors.get_mut().remove(id);
        self.title_errors.get_mut().remove(id);
        self.state_errors.get_mut().remove(id);
        self.laid_out.get_mut().remove(id);
        self.failed_views.remove(id);
        self.views.borrow_mut().remove(id)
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
            fullscreen_confirmed: false,
            pending_states: WindowStates::new(),
            state_errors: RefCell::new(BTreeSet::new()),
            main: false,
            named_nodes: BTreeSet::new(),
            item_states: BTreeMap::new(),
            item_children: Rc::default(),
            item_window: None,
            item_group: None,
            item_group_serial: 0,
            item_new_pending: BTreeSet::new(),
            failed_views: BTreeSet::new(),
            copies: BTreeMap::new(),
            contexts: BTreeMap::new(),
            title_errors: RefCell::new(BTreeSet::new()),
            empty_errors: RefCell::new(BTreeSet::new()),
            emptiness: RefCell::new(BTreeMap::new()),
            laid_out: RefCell::new(BTreeMap::new()),
            tree: Rc::new(RefCell::new(Layers::new(tree))),
            views: Rc::new(RefCell::new(BTreeMap::new())),
            tellers: BTreeMap::new(),
            focus_handles: BTreeMap::new(),
            bounds: BTreeMap::new(),
            root_focus_handle: None,
            splits: Vec::new(),
            tabs: Vec::new(),
            tab_drag: None,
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
            splitting: false,
            cycle_drop: None,
            given_zoom: None,
        }
    }
}

// The extension registry exists before an extension can ask for a client. Its
// slot is type-erased while the HTTP part is under review.
pub(crate) fn http_client_slot(cx: &App) -> Option<&OnceCell<Box<dyn Any>>> {
    cx.try_global::<Registry>()
        .map(|registry| &registry.http_client_slot)
}

struct WindowScope {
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
fn quiet_owner_scope(id: gpui::WindowId, cx: &App) -> WindowScope {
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
fn try_window_state(cx: &App) -> Option<Rc<RefCell<WindowState>>> {
    let registry = cx.try_global::<Registry>()?;
    Some(
        selected_window(cx)
            .and_then(|id| registry.windows.get(&id)?.upgrade())
            .unwrap_or_else(|| registry.default.clone()),
    )
}
fn window_state(cx: &App) -> Rc<RefCell<WindowState>> {
    try_window_state(cx).expect("the shell registry is initialized before accessing window state")
}
fn no_window(cx: &App) -> bool {
    cx.try_global::<Registry>()
        .is_some_and(|registry| registry.ever_opened && selected_window(cx).is_none())
}
fn selected_scope(cx: &App) -> Option<WindowScope> {
    selected_window(cx).map(|id| owner_scope(id, cx))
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

fn drop_target_at(cx: &App, position: Point<Pixels>) -> Option<NodeId> {
    #[cfg(any(debug_assertions, feature = "test-support"))]
    debug::record_drop_target_search();
    let state_handle = window_state(cx);
    let layout_state = state_handle.borrow();
    let registry = cx.try_global::<Registry>()?;
    // Tab bars retain their own indexed/append drop behavior.
    let drawn_bar = find_in_drawn(registry, &layout_state, cx, |node| {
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
    find_in_drawn(registry, &layout_state, cx, |node| {
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let (parent, _, _, _) = current_location(tree, node)?;
        let component = component_of(tree, &parent)?.as_str();
        if !matches!(component, "yard.tabs" | "yard.row" | "yard.column") {
            return None;
        }
        let zone = zone_at(*layout_state.bounds.get(node)?, position)?;
        Some((
            node.clone(),
            zone != DropZone::Center || component == "yard.tabs",
        ))
    })
    .and_then(|(node, accepts)| accepts.then_some(node))
}

fn drop_target_name(cx: &App, shown: &NodeId) -> NodeId {
    let state_handle = window_state(cx);
    let layout_state = state_handle.borrow();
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
    if is_copy_id(node.as_str()) || live_copy(cx, node.as_str()) {
        shell_move(cx, node, shown, "children", 0);
        return;
    }
    let (parent, component) = {
        let state_handle = window_state(cx);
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
        (parent, component.clone())
    };
    if component.as_str() == "yard.tabs" {
        if zone == DropZone::Center {
            if node == shown {
                window_state(cx).borrow_mut().cycle_drop = Some(node.clone());
                shell_move(cx, node, &parent, "children", usize::MAX);
                window_state(cx).borrow_mut().cycle_drop = None;
            } else {
                drop_on_tab_bar(cx, node, &parent);
                let in_target = {
                    let state_handle = window_state(cx);
                    let layout_state = state_handle.borrow();
                    let tree_handle = layout_state.tree.clone();
                    let layers = tree_handle.borrow();
                    current_location(layers.current(), node)
                        .is_some_and(|(current, _, _, _)| current == parent)
                };
                if in_target {
                    let tabs = window_state(cx).borrow().tabs.clone();
                    for tabs in tabs {
                        let _ = tabs.update(cx, |tabs, cx| {
                            if tabs.node == parent {
                                tabs.reselect = false;
                                tabs.select(node.clone(), cx);
                            }
                        });
                    }
                }
            }
        } else {
            if node == &parent {
                tracing::info!("moving a node onto itself would make a cycle");
                refresh_after_drop(cx);
                return;
            }
            split_on_drop(cx, window, node, &parent, shown == node, zone);
        }
    } else {
        let axis = if component.as_str() == "yard.row" {
            Axis::Horizontal
        } else {
            Axis::Vertical
        };
        if zone.axis() == Some(axis) {
            let shown_index = window_state(cx)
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
                drop_on_edge(cx, node, &parent, index, zone.edge());
            }
        } else {
            split_on_drop(cx, window, node, shown, shown == node, zone);
        }
    }
}

fn split_on_drop(
    cx: &mut App,
    window: &mut Window,
    node: &NodeId,
    target: &NodeId,
    self_drop: bool,
    zone: DropZone,
) {
    let _window_scope = window_scope(window, cx);
    let _group =
        tracing::info_span!("split-on-drop", node = %node, target = %target, edge = zone.name())
            .entered();
    let (parent, slot, index, split, tabs, previous) = {
        let state_handle = window_state(cx);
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
        (
            parent,
            slot,
            index,
            free("split"),
            free("tabs"),
            layers.user_layer().to_vec(),
        )
    };
    let children = SlotName::parse("children").unwrap();
    let operations = [
        (
            "add",
            split.clone(),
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
        ),
        (
            "move",
            target.clone(),
            Operation::Move {
                node: target.clone(),
                parent: split.clone(),
                slot: children.clone(),
                at: Position::Last,
            },
        ),
        (
            "add",
            tabs.clone(),
            Operation::Add {
                node: Node {
                    id: tabs.clone(),
                    component: ComponentId::parse("yard.tabs").unwrap(),
                    extension: "yard".into(),
                    props: Props::new(),
                },
                parent: split.clone(),
                slot: children.clone(),
                at: if zone.edge() == Edge::Before {
                    Position::First
                } else {
                    Position::Last
                },
            },
        ),
        (
            "move",
            node.clone(),
            Operation::Move {
                node: node.clone(),
                parent: tabs.clone(),
                slot: children,
                at: Position::Last,
            },
        ),
    ];
    window_state(cx).borrow_mut().splitting = true;
    for (done, (op, id, operation)) in operations.into_iter().enumerate() {
        if self_drop && done == 3 {
            window_state(cx).borrow_mut().cycle_drop = Some(node.clone());
        }
        let before = user_layer_len(cx);
        run_op("yard", Some(window), cx, op, id.as_str(), |_, _| {
            Ok(operation)
        });
        window_state(cx).borrow_mut().cycle_drop = None;
        if user_layer_len(cx) == before {
            // Rebuild from the unchanged startup default and the pre-drop layer;
            // selections, sizes, focus, and the file have not been changed.

            let state_handle = window_state(cx);
            let mut layout_state = state_handle.borrow_mut();
            let mut layers = layout_state.tree.borrow_mut();
            if done > 0 {
                layers.reset();
                for operation in previous {
                    layers
                        .apply(operation)
                        .expect("previously applied operation");
                }
            }
            drop(layers);
            layout_state.splitting = false;
            drop(layout_state);
            for id in [&tabs, &split] {
                let dropped = state_handle.borrow_mut().forget_node(id);
                if dropped.is_some() {
                    drop(dropped);
                    tracing::debug!(node = %id, "view dropped");
                }
            }
            let mut layout_state = state_handle.borrow_mut();
            layout_state
                .splits
                .retain(|split| split.upgrade().is_some());
            layout_state.tabs.retain(|tabs| tabs.upgrade().is_some());
            tracing::debug!(done, "split on drop undone");
            drop(layout_state);
            schedule_items(cx, false);
            cx.refresh_windows();
            return;
        }
    }
    window_state(cx).borrow_mut().splitting = false;
    reconcile_containers(cx);
    cx.refresh_windows();
    save(cx);
    schedule_items(cx, true);
}

fn refresh_after_drop(cx: &mut App) {
    let _window_scope = selected_scope(cx);
    cx.refresh_windows();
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

/// Records the end of a resize as one set-props on the split, as the shell.
fn record_resize(
    split: &NodeId,
    shown: &[NodeId],
    preferred: &[Option<Pixels>],
    resized: yard_ui::Resized,
    cx: &mut App,
) {
    let _window_scope = selected_scope(cx);
    if shown.iter().any(|node| is_copy_id(node.as_str())) {
        let entity = window_state(cx)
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
                split.set_sizes(split.shares.clone(), split.sizes.clone(), cx);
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
        yard_ui::Resized::Reset => serde_json::json!({"shares": null}),
        yard_ui::Resized::Dragged { sizes, .. } => {
            let current = {
                let state_handle = window_state(cx);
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
                        || (is_hidden(cx, child.as_str()) && !snapped_open.contains(&index))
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
            serde_json::Value::Object(patch)
        }
    };
    if props.as_object().is_some_and(|props| !props.is_empty()) {
        let props = encode_props(props);
        run_op("yard", None, cx, "props", split.as_str(), |_, node| {
            Ok(Operation::SetProps {
                node,
                props: props?,
            })
        });
    }
    for (indices, hidden, op) in [
        (&snapped_shut, true, "hide"),
        (&snapped_open, false, "show"),
    ] {
        for index in indices {
            if let Some(node) = shown.get(*index) {
                run_op("yard", None, cx, op, node.as_str(), |_, node| {
                    Ok(Operation::SetHidden { node, hidden })
                });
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
    views: &ViewMap,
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
                    && views.contains_key(*child)
                    && !node_emptiness(
                        registry,
                        layout_state,
                        tree,
                        views,
                        child,
                        Emptiness::Remembered,
                        cx,
                    )
                    .0
            })
            .map(|child| node_minimum(registry, layout_state, tree, views, child, rem_size, cx))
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
    fn prepare(&mut self, window: &Window, cx: &App) {
        self.rem_size = window.rem_size();
        self.reconcile(cx, Emptiness::Layout);
    }

    fn reconcile(&mut self, cx: &App, mode: Emptiness<'_>) {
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
        let nodes = {
            let state_handle = window_state(cx);
            let layout_state = state_handle.borrow();
            let registry = cx.global::<Registry>();
            let layers = self.slots.tree.borrow();
            let tree = layers.current();
            let views = self.slots.views.borrow();
            let nodes: Vec<_> = slot_nodes(
                tree,
                &layout_state.item_children.borrow(),
                &self.node,
                "children",
            )
            .into_iter()
            .filter(|child| {
                views.contains_key(child)
                    && !node_emptiness(registry, &layout_state, tree, &views, child, mode, cx).0
            })
            .collect();
            nodes
        };
        let same_children = nodes == self.shown_nodes;
        let (shares, given): (Vec<_>, Vec<_>) = nodes
            .iter()
            .map(|node| {
                let (mut child, given) = self.size_for(node, cx);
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
    fn size_for(&self, node: &NodeId, cx: &App) -> (yard_ui::AxisChild, Option<yard_ui::AxisSize>) {
        let state_handle = window_state(cx);
        let layout_state = state_handle.borrow();
        let registry = cx.global::<Registry>();
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let views = layout_state.views.borrow();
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
        let min = node_minimum(
            registry,
            &layout_state,
            tree,
            &views,
            node,
            self.rem_size,
            cx,
        )
        .along(self.axis);
        (
            yard_ui::AxisChild {
                size,
                min,
                collapsed: hidden(tree, node),
            },
            given.then_some(size),
        )
    }

    fn set_sizes(&mut self, shares: BTreeMap<String, f32>, sizes: BTreeMap<String, f32>, cx: &App) {
        self.shares = shares;
        self.sizes = sizes;
        let (shown, given) = self
            .shown_nodes
            .iter()
            .map(|node| self.size_for(node, cx))
            .unzip();
        *self.shown_shares.borrow_mut() = shown;
        self.shown_given = given;
    }
}

impl Render for Split {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        self.prepare(window, cx);
        let children = self
            .shown_nodes
            .iter()
            .cloned()
            .filter_map(|id| {
                self.slots
                    .views
                    .borrow()
                    .get(&id)
                    .cloned()
                    .map(|view| (id, view))
            })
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
        let preferred: Vec<Option<Pixels>> = self
            .shown_given
            .iter()
            .map(|given| match given {
                Some(yard_ui::AxisSize::Fixed(preferred)) => Some(*preferred),
                _ => None,
            })
            .collect();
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
                let state_handle = window_state(cx);
                let layout_state = state_handle.borrow();
                let registry = cx.global::<Registry>();
                let allowed = required_rule_error(
                    registry,
                    &layout_state,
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
            record_resize(&split, &shown, &preferred, resized, cx);
        })
    }
}

struct TabsView {
    node: NodeId,
    slots: Slots,
    selected: Option<NodeId>,
    /// Whether the next layout selects the first child with a tab, from what
    /// the views say then: the selection was chosen from remembered emptiness.
    reselect: bool,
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
    pending: Option<String>,
}

impl TabsView {
    /// The children that have a tab: shown and not empty.
    fn shown(&self, cx: &App, mode: Emptiness<'_>) -> Vec<NodeId> {
        self.slots
            .nodes("children")
            .into_iter()
            .filter(|node| !empty_now(cx, node, mode))
            .collect()
    }

    /// Outside layout: moves the selection off a child that is hidden or
    /// gone, provisionally, and lets the next layout choose from fresh
    /// emptiness. A selected child that only seems empty is left to it.
    fn reconcile_selection(&mut self, cx: &App) {
        let nodes = self.slots.nodes("children");
        if !self
            .selected
            .as_ref()
            .is_some_and(|node| nodes.contains(node))
        {
            self.choose_first(cx);
        }
    }

    /// Selects the first child with a tab by remembered emptiness, and lets
    /// the next layout choose again from fresh emptiness.
    fn choose_first(&mut self, cx: &App) {
        self.selected = self.shown(cx, Emptiness::Remembered).first().cloned();
        self.reselect = true;
    }

    /// Selects the first of `nodes` when the selected child is not among them.
    fn select_shown(&mut self, nodes: &[NodeId]) {
        if !self
            .selected
            .as_ref()
            .is_some_and(|node| nodes.contains(node))
        {
            self.selected = nodes.first().cloned();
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
        self.reselect = false;
    }

    fn select(&mut self, node: NodeId, cx: &mut Context<Self>) {
        self.pending = None;
        if self.selected.as_ref() == Some(&node) {
            return;
        }
        self.selected = Some(node.clone());
        cx.notify();
        tracing::debug!(tabs = %self.node, tab = %node, "tab selected");
        state_changed(cx);
    }
}

impl Render for TabsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        let nodes = self.shown(cx, Emptiness::Layout);
        if self.pending.is_some() {
            self.give_pending(&nodes, true);
        } else if std::mem::take(&mut self.reselect) {
            self.selected = nodes.first().cloned();
        } else {
            self.select_shown(&nodes);
        }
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
            .map(|node| {
                let entity = cx.entity().downgrade();
                let click_node = node.clone();
                let target_node = node.clone();
                let target_parent = parent.clone();
                let (label, icon) = tab_title(node, cx);
                let dragged = DraggedNode {
                    node: node.clone(),
                    label: label.clone(),
                    icon,
                };
                let tab = yard_ui::Tab::new(SharedString::from(node.to_string()), label);
                let tab = if let Some(icon) = icon {
                    tab.icon(icon)
                } else {
                    tab
                };
                let required = {
                    let state_handle = window_state(cx);
                    let layout_state = state_handle.borrow();
                    let registry = cx.global::<Registry>();
                    let tree_handle = layout_state.tree.clone();
                    let layers = tree_handle.borrow();
                    node_of(layers.current(), node)
                        .is_some_and(|node| registry.required.contains(&node.component))
                };
                let tab = if item_tabs && is_copy_id(node.as_str()) {
                    let tabs = parent.clone();
                    let key = SharedString::from(
                        node.as_str()
                            .split_once('@')
                            .map_or("", |(_, key)| key)
                            .to_owned(),
                    );
                    tab.on_close(move |window, cx| close_item_clicked(&tabs, &key, window, cx))
                } else if required || is_copy_id(node.as_str()) {
                    tab
                } else {
                    let node = node.clone();
                    tab.on_close(move |window, cx| {
                        let _window_scope = window_context(window, cx);
                        tracing::debug!(node = %node, "tab close");
                        Extension::shell().remove(cx, node.as_str());
                    })
                };
                tab.selected(Some(node) == self.selected.as_ref())
                    .on_click(move |window, cx| {
                        let _window_scope = window_context(window, cx);
                        let _ = entity.update(cx, |tabs, cx| tabs.select(click_node.clone(), cx));
                    })
                    .on_drag(dragged, |dragged, window, cx| {
                        let _window_scope = window_context(window, cx);
                        tracing::debug!(node = %dragged.node, "drag started");
                        let preview = cx.new(|_| dragged.clone());
                        // GPUI's active drag is app-wide. Only its source window may cancel it.
                        window_state(cx).borrow_mut().tab_drag = Some(preview.downgrade());
                        preview.into()
                    })
                    .on_drop::<DraggedNode>(move |dragged, window, cx| {
                        let _window_scope = window_scope(window, cx);
                        drop_on_tab(cx, &dragged.node, &target_parent, &target_node);
                    })
            })
            .collect();
        let bar_parent = self.node.clone();
        let bar_entity = cx.entity().downgrade();
        let mouse_focus = window_state(cx)
            .borrow()
            .focus_handles
            .get(&self.node)
            .map(|focus| focus.handle.clone());
        let bar = yard_ui::TabBar::new(SharedString::from(self.node.to_string()))
            .tabs(tabs)
            .track_scroll(&self.scroll)
            .when_some(mouse_focus, |bar, focus| bar.focus_on_mouse_down(focus))
            .on_drop::<DraggedNode>(move |dragged, window, cx| {
                let _window_scope = window_scope(window, cx);
                drop_on_tab_bar(cx, &dragged.node, &bar_parent);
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
        let items = items::elements(cx, Bar::tabs(self.node.to_string()));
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
                            let _window_scope = window_scope(window, cx);
                            drop_on_tab_bar(cx, &dragged.node, &append_parent);
                        })
                        .children(items.into_iter().enumerate().map(|(index, item)| {
                            tab_region(index as isize + 2, div()).child(item)
                        })),
                );
        }
        let content = div().flex().flex_col().size_full();
        content
            .on_children_prepainted(move |children_bounds, window, cx| {
                let _window_scope = window_context(window, cx);
                let _ = bar_entity.update(cx, |tabs, _| {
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
                });
            })
            .on_scroll(cx.listener(|tabs, _: &ScrollEvent, _, _| {
                let offset = tabs.scroll.offset();
                if offset != tabs.seen_offset {
                    tabs.seen_offset = offset;
                    tracing::trace!(tabs = %tabs.node, offset = ?offset.x, "tab bar scrolled");
                }
            }))
            .child(
                tab_region(0, div().flex_none().w_full())
                    .id("tabs-bar-region")
                    .child(bar),
            )
            .children(
                selected_index
                    .and_then(|index| nodes.get(index))
                    .and_then(|node| self.slots.views.borrow().get(node).cloned())
                    .map(|view| tab_region(1, div().flex_1().min_h_0()).child(view)),
            )
    }
}

fn tab_title(node: &NodeId, cx: &App) -> (SharedString, Option<yard_ui::IconName>) {
    node_title(node, cx).unwrap_or_else(|| (SharedString::from(node.to_string()), None))
}

fn node_title(node: &NodeId, cx: &App) -> Option<(SharedString, Option<yard_ui::IconName>)> {
    let state_handle = window_state(cx);
    let layout_state = state_handle.borrow();
    let registry = cx.global::<Registry>();
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let component = node_of(layers.current(), node).map(|node| &node.component)?;
    let reader = registry.titles.get(component)?;
    let views = layout_state.views.borrow();
    let view = views.get(node)?;
    let wrapped = view
        .clone()
        .downcast::<NodeView>()
        .expect("the registry stores node views");
    match reader(&wrapped.read(cx).view, cx) {
        Some((title, icon)) => {
            tracing::trace!(node = %node, found = true, "tab title");
            Some((title, icon))
        }
        None => {
            if layout_state.title_errors.borrow_mut().insert(node.clone()) {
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
    views: &ViewMap,
    node: &NodeId,
    mode: Emptiness<'_>,
    cx: &App,
) -> (bool, bool) {
    if mode == Emptiness::Layout
        && let Some(laid_out) = layout_state.laid_out.borrow().get(node)
    {
        return *laid_out;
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
                    .emptiness
                    .borrow()
                    .get(node)
                    .copied()
                    .unwrap_or(false)
            } else {
                read_view_empty(layout_state, views, node, reader, cx)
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
                .filter(|child| views.contains_key(child))
                .collect();
        let mut any_empty = false;
        let mut none_shown = true;
        for child in &children {
            let (child_empty, child_can) =
                node_emptiness(registry, layout_state, tree, views, child, mode, cx);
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
        layout_state
            .laid_out
            .borrow_mut()
            .insert(node.clone(), (empty, can));
        if can {
            tracing::trace!(node = %node, empty, "empty");
            let previous = layout_state
                .emptiness
                .borrow_mut()
                .insert(node.clone(), empty);
            if previous.is_some_and(|previous| previous != empty) {
                tracing::debug!(node = %node, empty, "emptiness changed");
            }
        } else if layout_state.emptiness.borrow_mut().remove(node) == Some(true) {
            // A container that lost the children that could be empty is no
            // longer empty.
            tracing::debug!(node = %node, empty, "emptiness changed");
        }
    }
    (empty, can)
}

fn read_view_empty(
    layout_state: &WindowState,
    views: &ViewMap,
    node: &NodeId,
    reader: &EmptyReader,
    cx: &App,
) -> bool {
    let Some(view) = views.get(node) else {
        return false;
    };
    let wrapped = view
        .clone()
        .downcast::<NodeView>()
        .expect("the registry stores node views");
    match reader(&wrapped.read(cx).view, cx) {
        Some(empty) => empty,
        None => {
            if layout_state.empty_errors.borrow_mut().insert(node.clone()) {
                log::error!("view of node {node} is not the type that says whether it is empty");
            }
            tracing::trace!("view of node {node} is not the type that says whether it is empty");
            false
        }
    }
}

fn empty_now(cx: &App, node: &NodeId, mode: Emptiness<'_>) -> bool {
    let state_handle = window_state(cx);
    let layout_state = state_handle.borrow();
    let Some(registry) = cx.try_global::<Registry>() else {
        return false;
    };
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let views = layout_state.views.borrow();
    node_emptiness(
        registry,
        &layout_state,
        layers.current(),
        &views,
        node,
        mode,
        cx,
    )
    .0
}

fn runtime_id(cx: &App, node: &str) -> Option<NodeId> {
    cx.try_global::<Registry>()?;
    NodeId::parse(node).ok().or_else(|| {
        window_state(cx)
            .borrow()
            .copies
            .keys()
            .find(|id| id.as_str() == node)
            .cloned()
    })
}

/// Returns whether a node is empty now: its view says so, or it is a
/// container whose children are all empty or hidden.
pub fn is_empty(cx: &App, node: &str) -> bool {
    if no_window(cx) {
        tracing::info!("no window");
        return false;
    }
    runtime_id(cx, node).is_some_and(|node| empty_now(cx, &node, Emptiness::Ask))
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

fn drop_on_tab(cx: &mut App, node: &NodeId, parent: &NodeId, target_tab: &NodeId) {
    let _window_scope = selected_scope(cx);
    refresh_after_drop(cx);
    if is_copy_id(node.as_str()) || live_copy(cx, node.as_str()) {
        shell_move(cx, node, parent, "children", 0);
        return;
    }
    let index = {
        let tree_handle = window_state(cx).borrow().tree.clone();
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
    shell_move(cx, node, parent, "children", index);
}

fn drop_on_tab_bar(cx: &mut App, node: &NodeId, parent: &NodeId) {
    let _window_scope = selected_scope(cx);
    refresh_after_drop(cx);
    {
        let tree_handle = window_state(cx).borrow().tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        if is_own_position(tree, node, parent, "children", usize::MAX) {
            tracing::debug!(node = %node, "drop ignored");
            return;
        }
    }
    shell_move(cx, node, parent, "children", usize::MAX);
}

fn drop_on_edge(cx: &mut App, node: &NodeId, split_id: &NodeId, shown_index: usize, edge: Edge) {
    let _window_scope = selected_scope(cx);
    refresh_after_drop(cx);
    let shown_child = try_window_state(cx).and_then(|state_handle| {
        let layout_state = state_handle.borrow();
        layout_state
            .splits
            .iter()
            .filter_map(|weak| weak.upgrade())
            .find(|split| &split.read(cx).node == split_id)
            .and_then(|split| split.read(cx).shown_nodes.get(shown_index).cloned())
    });
    let Some(shown_child) = shown_child else {
        return;
    };
    let index = {
        let tree_handle = window_state(cx).borrow().tree.clone();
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
    shell_move(cx, node, split_id, "children", index);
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

fn shell_move(cx: &mut App, node: &NodeId, parent: &NodeId, slot: &str, index: usize) {
    run_op("yard", None, cx, "move", node.as_str(), |_, node| {
        let slot = SlotName::parse(slot)
            .map_err(|error| format!("invalid slot name {slot:?}: {error}"))?;
        Ok(Operation::Move {
            node,
            parent: parent.clone(),
            slot,
            at: Position::Index(index),
        })
    });
}

/// Returns a node's own visibility flag for extension controls.
pub fn is_hidden(cx: &App, node: &str) -> bool {
    if no_window(cx) {
        tracing::info!("no window");
        return false;
    }
    let id = if is_copy_id(node) || live_copy(cx, node) {
        node.split_once('@')
            .and_then(|(template, _)| NodeId::parse(template).ok())
    } else {
        NodeId::parse(node).ok()
    };
    id.is_some_and(|node| {
        try_window_state(cx).is_some_and(|state_handle| {
            let layout_state = state_handle.borrow();
            layout_state.tree.borrow().current().is_hidden(&node)
        })
    })
}

/// Returns the number of recorded runtime layout operations.
pub fn user_layer_len(cx: &App) -> usize {
    if no_window(cx) {
        tracing::info!("no window");
        return 0;
    }
    try_window_state(cx).map_or(0, |state_handle| {
        let layout_state = state_handle.borrow();
        layout_state.tree.borrow().user_layer().len()
    })
}

/// Returns the number of recorded runtime layout operations for this window.
pub fn window_user_layer_len(window: &Window, cx: &App) -> usize {
    let _scope = window_context(window, cx);
    user_layer_len(cx)
}

/// Sets the file where the user layer is saved and from which it is restored.
pub fn set_layout_file(cx: &mut App, path: PathBuf) {
    tracing::debug!(path = %path.display(), "layout file set");
    cx.default_global::<SavedFiles>();
    cx.default_global::<Registry>().layout_file = Some(path);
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
                let owns_title = session_window_state(cx, id)
                    .is_some_and(|state| state.borrow().own_title.is_some());
                if !owns_title && titled_windows.get(&id) != Some(&title) {
                    let _ =
                        cx.update_window(handle, |_, window, _| window.set_window_title(&title));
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
    session_window_state(cx, window.window_handle().window_id())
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
    if let Some(state) = session_window_state(cx, id) {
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
    set_app_action_handler(cx, |_: &NewWindow, cx| new_window(cx));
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
        let _ = yard_i18n::register(cx, "yard_shell", locale, catalog);
    }
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    crate::menu_bar::register_menu_bar(cx);
}

/// Binds the shell's default keys, including the application-wide quit key.
pub fn bind_default_keys(cx: &mut App) {
    let page_keys: [(&str, Box<dyn Action>, Option<&str>); 3] = [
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
            Box::new(ClosePage),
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
    let count =
        DEFAULT_KEYS.len() + 5 + standard_menu_keys.len() + undo_keys.len() + page_keys.len();
    let _group = tracing::info_span!("keys-bind", count).entered();
    let mut keys: Vec<(&str, Box<dyn Action>, Option<&str>)> = DEFAULT_KEYS
        .iter()
        .map(|&(keys, action)| {
            let action: Box<dyn Action> = match action {
                LayoutAction::ToggleZoom => Box::new(ToggleZoom),
                LayoutAction::Hide => Box::new(Hide),
                LayoutAction::FocusLeft => Box::new(FocusLeft),
                LayoutAction::FocusRight => Box::new(FocusRight),
                LayoutAction::FocusUp => Box::new(FocusUp),
                LayoutAction::FocusDown => Box::new(FocusDown),
                LayoutAction::SelectNextTab => Box::new(SelectNextTab),
                LayoutAction::SelectPreviousTab => Box::new(SelectPreviousTab),
            };
            (keys, action, Some("Shell"))
        })
        .collect();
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
    keys.extend(page_keys);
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

/// Returns the node currently filling the body for extension controls.
pub fn zoomed(cx: &App) -> Option<String> {
    if no_window(cx) {
        tracing::info!("no window");
        return None;
    }
    try_window_state(cx).and_then(|state_handle| {
        let layout_state = state_handle.borrow();
        layout_state.zoomed.as_ref().map(ToString::to_string)
    })
}

/// Returns the node currently shown by a tabs container.
pub fn selected_tab(cx: &App, tabs: &str) -> Option<NodeId> {
    if no_window(cx) {
        tracing::info!("no window");
        return None;
    }
    let node = NodeId::parse(tabs).ok()?;
    try_window_state(cx)?
        .borrow()
        .tabs
        .iter()
        .filter_map(|tabs| tabs.upgrade())
        .find_map(|tabs| {
            let tabs = tabs.read(cx);
            (tabs.node == node).then(|| tabs.selected.clone()).flatten()
        })
}

#[derive(Clone, Copy)]
enum LayoutAction {
    ToggleZoom,
    Hide,
    SelectNextTab,
    SelectPreviousTab,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
}

impl LayoutAction {
    fn name(self) -> &'static str {
        match self {
            Self::ToggleZoom => "ToggleZoom",
            Self::Hide => "Hide",
            Self::SelectNextTab => "SelectNextTab",
            Self::SelectPreviousTab => "SelectPreviousTab",
            Self::FocusLeft => "FocusLeft",
            Self::FocusRight => "FocusRight",
            Self::FocusUp => "FocusUp",
            Self::FocusDown => "FocusDown",
        }
    }
}

fn layout_action(action: LayoutAction, node: Option<&NodeId>, window: &mut Window, cx: &mut App) {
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
    let shell = Extension::shell();
    let applied = match action {
        LayoutAction::ToggleZoom => {
            let previous = zoomed(cx);
            if previous.is_some() {
                shell.zoom_out(cx);
            } else {
                shell.set_zoomed(cx, node.as_str());
            }
            zoomed(cx) != previous
        }
        LayoutAction::Hide => {
            set_hidden("yard", Some(window), cx, node.as_str(), true);
            if is_copy_id(node.as_str()) || live_copy(cx, node.as_str()) {
                false
            } else if is_hidden(cx, node.as_str()) {
                let state = window_state(cx);
                let state = state.borrow();
                if let Some(handle) = state.root_focus_handle.clone() {
                    handle.focus(window, cx);
                }
                true
            } else {
                false
            }
        }
        LayoutAction::FocusLeft
        | LayoutAction::FocusRight
        | LayoutAction::FocusUp
        | LayoutAction::FocusDown => {
            focus_by_direction(action, node, window, cx);
            return;
        }
        LayoutAction::SelectNextTab | LayoutAction::SelectPreviousTab => select_adjacent_tab(
            &shell,
            cx,
            window,
            node,
            matches!(action, LayoutAction::SelectNextTab),
        ),
    };
    if applied {
        tracing::debug!("done");
    }
}

fn focus_by_direction(action: LayoutAction, node: &NodeId, window: &mut Window, cx: &mut App) {
    let _window_scope = window_scope(window, cx);
    let bounds = window_state(cx).borrow().bounds.get(node).copied();
    let Some(bounds) = bounds else {
        tracing::info!(reason = "no bounds for the focused node", "refused");
        return;
    };
    focus_from_bounds(action, bounds, window, cx);
}

/// Moves the focus to the node or the bar item next to `bounds` in the
/// action's direction.
fn focus_from_bounds(
    action: LayoutAction,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let state_handle = window_state(cx);
    let layout_state = state_handle.borrow();
    let registry = cx.global::<Registry>();
    let reason = match action {
        LayoutAction::FocusLeft => "no node on the left",
        LayoutAction::FocusRight => "no node on the right",
        LayoutAction::FocusUp => "no node above",
        LayoutAction::FocusDown => "no node below",
        _ => unreachable!(),
    };
    let center = bounds.center();
    let distance = gpui::px(4.);
    let mut point = match action {
        LayoutAction::FocusLeft => Point::new(bounds.left() - distance, center.y),
        LayoutAction::FocusRight => Point::new(bounds.right() + distance, center.y),
        LayoutAction::FocusUp => Point::new(center.x, bounds.top() - distance),
        LayoutAction::FocusDown => Point::new(center.x, bounds.bottom() + distance),
        _ => unreachable!(),
    };
    let mut shown = BTreeSet::new();
    find_in_drawn::<()>(registry, &layout_state, cx, |node| {
        shown.insert(node.clone());
        None
    });
    let window_bounds = Bounds::new(Point::default(), window.viewport_size());
    let target = loop {
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let mut inside_shown = window_bounds.contains(&point);
        let target = find_in_drawn(registry, &layout_state, cx, |candidate| {
            let candidate_bounds = layout_state.bounds.get(candidate);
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
            let bounds = layout_state.bounds.get(candidate);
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
            break target.map(Ok).or(item.map(Err));
        }
        match action {
            LayoutAction::FocusLeft => point.x -= distance,
            LayoutAction::FocusRight => point.x += distance,
            LayoutAction::FocusUp => point.y -= distance,
            LayoutAction::FocusDown => point.y += distance,
            _ => unreachable!(),
        }
    };
    match target {
        Some(Ok(target)) => {
            if let Some(focus) = layout_state.focus_handles.get(&target) {
                focus.handle.focus(window, cx);
                tracing::debug!(target = %target, "done");
                return;
            }
        }
        Some(Err(item)) => {
            item.focus(window, cx);
            tracing::debug!(target = "item", "done");
            return;
        }
        None => {}
    }
    tracing::info!(reason, bounds = ?bounds, point = ?point, "refused");
}

fn select_adjacent_tab(
    shell: &Extension,
    cx: &mut App,
    window: &mut Window,
    node: &NodeId,
    next: bool,
) -> bool {
    let _window_scope = window_scope(window, cx);
    let tabs = {
        let state_handle = window_state(cx);
        let layout_state = state_handle.borrow();
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let mut current = node.clone();
        loop {
            if component_of(tree, &current)
                .is_some_and(|component| component.as_str() == "yard.tabs")
            {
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
    };
    let Some(tabs) = tabs else {
        tracing::info!(reason = "no tabs container holds it", "refused");
        return false;
    };
    let selected = tabs.update(cx, |tabs, cx| {
        // The focused node's view is being updated by this action: every
        // other child's emptiness is read now.
        let nodes = tabs.shown(cx, Emptiness::AskBesides(node));
        if std::mem::take(&mut tabs.reselect) {
            tabs.selected = nodes.first().cloned();
        } else {
            tabs.select_shown(&nodes);
        }
        if nodes.is_empty() {
            tracing::info!(reason = "no tabs", "refused");
            return None;
        }
        if nodes.len() == 1 {
            tracing::info!(reason = "one tab", "refused");
            return None;
        }
        let index = nodes
            .iter()
            .position(|node| Some(node) == tabs.selected.as_ref())?;
        let adjacent = if next {
            (index + 1) % nodes.len()
        } else {
            (index + nodes.len() - 1) % nodes.len()
        };
        let zoom_inside = {
            let state_handle = window_state(cx);
            let layout_state = state_handle.borrow();
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            let mut current = layout_state.zoomed.clone();
            let mut inside = false;
            while let Some(node) = current {
                let Some((parent, _, _, _)) = current_location(tree, &node) else {
                    break;
                };
                if parent == tabs.node {
                    inside = true;
                    break;
                }
                current = Some(parent);
            }
            inside
        };
        if zoom_inside {
            shell.zoom_out(cx);
        }
        tabs.select(nodes[adjacent].clone(), cx);
        Some(tabs.node.clone())
    });
    if let Some(node) = selected {
        let handle = window_state(cx)
            .borrow()
            .focus_handles
            .get(&node)
            .map(|focus| focus.handle.clone());
        if let Some(handle) = handle {
            handle.focus(window, cx);
        }
        true
    } else {
        false
    }
}

/// Returns the innermost shown node that contains the keyboard focus.
pub fn focused_node(window: &Window, cx: &App) -> Option<NodeId> {
    let _window_scope = window_context(window, cx);
    if no_window(cx) {
        tracing::info!("no window");
        return None;
    }
    node_containing_focus(&window.focused(cx)?, window, cx)
}

fn node_containing_focus(target: &FocusHandle, window: &Window, cx: &App) -> Option<NodeId> {
    let state_handle = try_window_state(cx)?;
    let layout_state = state_handle.borrow();
    let registry = cx.try_global::<Registry>()?;
    find_in_drawn(registry, &layout_state, cx, |node| {
        (!is_frame_node(node)
            && layout_state
                .focus_handles
                .get(node)
                .is_some_and(|focus| focus.handle.contains(target, window)))
        .then(|| node.clone())
    })
}

/// Returns the last drawn bounds of a shown node.
pub fn node_bounds(cx: &App, node: &str) -> Option<Bounds<Pixels>> {
    if no_window(cx) {
        tracing::info!("no window");
        return None;
    }
    let target = runtime_id(cx, node)?;
    let state_handle = window_state(cx);
    let layout_state = state_handle.borrow();
    let registry = cx.try_global::<Registry>()?;
    find_in_drawn(registry, &layout_state, cx, |current| {
        (current == &target)
            .then(|| layout_state.bounds.get(current).copied())
            .flatten()
    })
}

/// Takes a shown node's focus handle from its shell wrapper. Track it on a
/// component element with an ID and an accessibility role.
pub fn focus_handle(cx: &App, node: &str) -> Option<FocusHandle> {
    let focus = shown_node_focus(cx, node).or_else(|| {
        let target = runtime_id(cx, node)?;
        let state = try_window_state(cx)?;
        let state = state.borrow();
        if state.views.borrow().contains_key(&target) {
            return None;
        }
        // The factory can claim the handle before its view enters the registry.
        state.focus_handles.get(&target).cloned()
    })?;
    focus.taken.set(true);
    Some(focus.handle.clone())
}

/// Returns a shown node's focus handle for queries or programmatic focus,
/// leaving focus tracking with its current owner.
pub fn node_focus_handle(cx: &App, node: &str) -> Option<FocusHandle> {
    shown_node_focus(cx, node).map(|focus| focus.handle.clone())
}

fn shown_node_focus(cx: &App, node: &str) -> Option<Rc<NodeFocus>> {
    if no_window(cx) {
        tracing::info!("no window");
        return None;
    }
    let target = runtime_id(cx, node)?;
    if is_frame_node(&target) {
        return None;
    }
    let state_handle = window_state(cx);
    let layout_state = state_handle.borrow();
    let registry = cx.try_global::<Registry>()?;
    find_in_drawn(registry, &layout_state, cx, |current| {
        (current == &target)
            .then(|| layout_state.focus_handles.get(current).cloned())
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
    let views = layout_state.views.borrow();
    let drawn_root = tree.root().map(|root| &root.id)?;
    let zoomed = layout_state
        .zoomed
        .as_ref()
        .filter(|node| views.contains_key(*node));
    // A page shows in the body over the root: the root's tree is not shown.
    let covered = selected_window(cx).is_some_and(|window| pages::top(cx, window).is_some());
    let is_empty = |node: &NodeId| {
        node_emptiness(
            registry,
            layout_state,
            tree,
            &views,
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
        views: &ViewMap,
        is_empty: &dyn Fn(&NodeId) -> bool,
        tabs_selected: &BTreeMap<NodeId, Option<NodeId>>,
        zoomed: Option<&NodeId>,
        covered: bool,
        current: &NodeId,
        visit: &mut impl FnMut(&NodeId) -> Option<T>,
    ) -> Option<T> {
        if hidden(tree, current) || !views.contains_key(current) || is_empty(current) {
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
                views,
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
                    views,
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
                            views,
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
        &views,
        &is_empty,
        &tabs_selected,
        zoomed,
        covered,
        drawn_root,
        &mut visit,
    )
}

fn save(cx: &App) {
    super::session::layout_changed(cx);
    let Some((path, ops)) = cx.try_global::<Registry>().and_then(|registry| {
        let state_handle = window_state(cx);
        let layout_state = state_handle.borrow();
        if !layout_state.default_fixed {
            return None;
        }
        let path = layout_path(registry, &layout_state)?;
        Some((path, layout_state.saved_user_layer()))
    }) else {
        return;
    };
    check_layout_file(cx, &path);
    let save_group = || tracing::info_span!("layout-save", operations = ops.len());
    if skip_saved_file(cx, &path, save_group) {
        return;
    }
    let _group = save_group().entered();
    if write_atomic(&path, encode(&ops).as_bytes()).is_ok() {
        tracing::debug!("saved");
    }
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

fn component_of<'a>(tree: &'a Tree, id: &NodeId) -> Option<&'a ComponentId> {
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

fn reconcile_containers(cx: &mut App) {
    let (splits, tabs) = {
        let state_handle = window_state(cx);
        let mut layout_state = state_handle.borrow_mut();
        layout_state
            .splits
            .retain(|split| split.upgrade().is_some());
        layout_state.tabs.retain(|tabs| tabs.upgrade().is_some());
        (layout_state.splits.clone(), layout_state.tabs.clone())
    };
    for split in splits {
        let _ = split.update(cx, |split, cx| {
            split.reconcile(cx, Emptiness::Remembered);
            let layers = split.slots.tree.borrow();
            for (node, child) in split
                .shown_nodes
                .iter()
                .zip(split.shown_shares.borrow_mut().iter_mut())
            {
                child.collapsed = hidden(layers.current(), node);
            }
        });
    }
    for tabs in tabs {
        let _ = tabs.update(cx, |tabs, cx| tabs.reconcile_selection(cx));
    }
}

fn set_hidden(
    extension: &str,
    window: Option<&mut Window>,
    cx: &mut App,
    node: &str,
    hidden: bool,
) {
    let op = if hidden { "hide" } else { "show" };
    run_op(extension, window, cx, op, node, |_, node| {
        Ok(Operation::SetHidden { node, hidden })
    });
}

// Keep one delivery per applied change, but read its props only after the
// listener releases its entity. Preserve both its window and tracing parent.
fn defer_props(node: &NodeId, cx: &mut App, span: tracing::Span) {
    let state = window_state(cx);
    let Some(teller) = state.borrow().tellers.get(node).cloned() else {
        return;
    };
    let state = Rc::downgrade(&state);
    let node = node.clone();
    let owner = selected_window(cx);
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
            if !state
                .tellers
                .get(&node)
                .is_some_and(|current| Rc::ptr_eq(current, &teller))
            {
                return;
            }
            if let Some(copy) = state.copies.get(&node) {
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

fn run_op(
    extension: &str,
    window: Option<&mut Window>,
    cx: &mut App,
    op: &'static str,
    node: &str,
    build: impl FnOnce(String, NodeId) -> Result<Operation, String>,
) {
    let _window_scope = selected_scope(cx);
    let props_span = tracing::info_span!("layout-op", op, node, extension);
    let _group = props_span.enter();
    if no_window(cx) {
        tracing::info!("no window");
        return;
    }
    if is_copy_id(node) || live_copy(cx, node) {
        tracing::info!("{node} is a copy of an item slot");
        return;
    }
    let node_id = match NodeId::parse(node) {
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
    if !check_shell_rules(extension, cx, &operation) {
        return;
    }
    let added = match &operation {
        Operation::Add { node, .. } => Some(node.clone()),
        _ => None,
    };
    let applied = {
        let tree = window_state(cx).borrow().tree.clone();
        let mut tree = tree.borrow_mut();
        tree.apply(operation)
    };
    let Ok(applied) = applied else {
        return;
    };
    match applied {
        Applied::Added => {
            if let (Some(node), Some(window)) = (added, window) {
                let location = {
                    let state_handle = window_state(cx);
                    let layout_state = state_handle.borrow();
                    let registry = cx.global::<Registry>();
                    let tree_handle = layout_state.tree.clone();
                    let layers = tree_handle.borrow();
                    current_location(layers.current(), &node.id).and_then(|(owner, slot, _, _)| {
                        let component = component_of(layers.current(), &owner)?.clone();
                        let declared = registry.components.get(&component)?.slots.clone();
                        Some((owner, component, declared, slot))
                    })
                };
                let parent = location.as_ref().map(|(owner, component, declared, slot)| {
                    (owner, component, declared.as_slice(), slot)
                });
                let _ = create_view(&node, parent, window, cx);
            }
        }
        Applied::Removed(removed) => {
            let copies = window_state(cx)
                .borrow()
                .copies
                .keys()
                .filter(|copy| removed.contains(&template_id(copy)))
                .cloned()
                .collect::<Vec<_>>();
            for copy in copies {
                drop_copy(cx, &copy);
            }
            for id in removed {
                let dropped = {
                    let state_handle = window_state(cx);
                    let mut layout_state = state_handle.borrow_mut();
                    // Only explicit removal discards saved state still waiting for its node.
                    layout_state.pending_states.remove(id.as_str());
                    layout_state.forget_node(&id)
                };
                if dropped.is_some() {
                    drop(dropped);
                    tracing::debug!(node = %id, "view dropped");
                }
            }
        }
        Applied::PropsSet => {
            defer_props(&target_node, cx, props_span.clone());
        }
        Applied::Moved => {
            let state_handle = window_state(cx);
            let mut layout_state = state_handle.borrow_mut();
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            let mut moved = Vec::new();
            if let Some(node) = node_of(tree, &target_node) {
                collect_nodes(tree, node, &mut moved);
            }
            let moved = moved
                .into_iter()
                .map(|node| node.id)
                .collect::<BTreeSet<_>>();
            layout_state
                .failed_views
                .retain(|id| !moved.contains(&template_id(id)));
        }
        Applied::SetHidden(_) => {}
    }
    if window_state(cx).borrow_mut().splitting {
        return;
    }
    {
        let state_handle = window_state(cx);
        let mut layout_state = state_handle.borrow_mut();
        if layout_state.zoomed.as_ref().is_some_and(|node| {
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            !is_shown(tree, node) || !is_in_body(tree, node)
        }) {
            let node = layout_state.zoomed.take().unwrap();
            tracing::debug!(node = %node, "zoom cleared");
        }
    }
    reconcile_containers(cx);
    cx.refresh_windows();
    save(cx);
    schedule_items(cx, true);
}

fn schedule_registration_items(cx: &mut App) {
    let windows = cx
        .global::<Registry>()
        .windows
        .values()
        .filter_map(Weak::upgrade)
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
            let _ = window.update(cx, |_, window, cx| {
                let _window_scope = window_scope(window, cx);
                let _registration = registration.enter();
                sync_items(window, cx, true);
                reconcile_containers(cx);
                window.refresh();
            });
        }
    });
}

fn retry_registered_component(cx: &App, component: &ComponentId) {
    let registry = cx.global::<Registry>();
    let states = std::iter::once(registry.default.clone())
        .chain(registry.windows.values().filter_map(Weak::upgrade))
        .collect::<Vec<_>>();
    for state in states {
        let mut state = state.borrow_mut();
        let tree = state.tree.clone();
        let layers = tree.borrow();
        let retry = state
            .failed_views
            .iter()
            .filter(|id| {
                state
                    .copies
                    .get(*id)
                    .map(|node| &node.component)
                    .or_else(|| component_of(layers.current(), id))
                    == Some(component)
            })
            .cloned()
            .collect::<Vec<_>>();
        for id in retry {
            state.failed_views.remove(&id);
        }
    }
}

fn schedule_items(cx: &mut App, completed_operation: bool) {
    let state_handle = window_state(cx);
    let layout_state = state_handle.borrow();
    let registry = cx.global::<Registry>();
    if !layout_state.views_created
        || (registry.item_slots.is_empty() && layout_state.item_states.is_empty())
    {
        drop(layout_state);
        if completed_operation {
            notify_layout(cx);
        }
        return;
    }
    let windows = layout_state
        .item_window
        .iter()
        .filter(|(_, subscriptions)| subscriptions.upgrade().is_some())
        .map(|(window, _)| *window)
        .collect::<Vec<_>>();
    drop(layout_state);
    let owner = selected_window(cx);
    let operation = tracing::Span::current();
    cx.defer(move |cx| {
        let _owner = owner.map(|id| owner_scope(id, cx));
        if no_window(cx) {
            return;
        }
        let _group = operation.enter();
        for window in windows {
            let _ = window.update(cx, |_, window, cx| {
                let _window_scope = window_scope(window, cx);
                sync_items(window, cx, !completed_operation);
                reconcile_containers(cx);
                window.refresh();
            });
        }
        if completed_operation {
            notify_layout(cx);
        }
    });
}

/// Returns the key of an existing item-slot copy.
pub fn item(cx: &App, node: &str) -> Option<SharedString> {
    if no_window(cx) {
        tracing::info!("no window");
        return None;
    }
    let state_handle = try_window_state(cx)?;
    let layout_state = state_handle.borrow();
    layout_state.copies.keys().find(|id| id.as_str() == node)?;
    Some(node.split_once('@')?.1.to_owned().into())
}

fn drop_copy(cx: &mut App, id: &NodeId) {
    let state_handle = window_state(cx);
    let mut layout_state = state_handle.borrow_mut();
    // Only item-slot copies have a runtime node outside the layout tree.
    layout_state.copies.remove(id);
    let dropped = layout_state.forget_node(id);
    drop(layout_state);
    if dropped.is_some() {
        drop(dropped);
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
        if let Some(value) = layout_state
            .contexts
            .get(&current)
            .and_then(|models| models.get(&model))
        {
            return Some(value.clone());
        }
        let Some((parent, _, _, _)) = current_location(tree, &current) else {
            break;
        };
        current = parent;
    }
    registry.window_contexts.get(&model).cloned()
}

fn sync_items(window: &mut Window, cx: &mut App, notify: bool) {
    let _window_scope = window_scope(window, cx);
    let before = window_state(cx).borrow().item_children.borrow().clone();
    let (root, slots) = {
        let state_handle = window_state(cx);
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
        let state_handle = window_state(cx);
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
            .filter(|node| layout_state.views.borrow().contains_key(&node.id))
            .map(|node| node.id)
            .collect::<BTreeSet<_>>()
    };
    for id in template_views {
        drop_copy(cx, &id);
    }
    // A template moved out of an item slot becomes an ordinary view again.
    if let Some(root) = root {
        let _ = create_view(&root, None, window, cx);
    }
    let mut desired = BTreeSet::new();
    let mut active = BTreeSet::new();
    for (owner, slot, declaration, templates) in slots {
        let model = {
            let state_handle = window_state(cx);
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
        let mut state = window_state(cx)
            .borrow_mut()
            .item_states
            .remove(&address)
            .unwrap_or_default();
        let slot_label = format!("{owner}.{slot}");
        let subscriptions = window_state(cx)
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
        let old_children = window_state(cx)
            .borrow()
            .item_children
            .borrow()
            .get(&address)
            .cloned()
            .unwrap_or_default();
        for old in old_children {
            let key = old.as_str().split_once('@').map(|(_, key)| key);
            if key.is_some_and(|key| !keys.iter().any(|current| current.as_str() == key)) {
                drop_copy(cx, &old);
            }
        }
        let mut children = Vec::new();
        for key in &keys {
            let pending = templates
                .iter()
                .filter_map(|template| {
                    let id = NodeId::copy(&template.id, key).expect("validated item key");
                    desired.insert(id.clone());
                    let state_handle = window_state(cx);
                    let layout_state = state_handle.borrow();
                    let tree_handle = layout_state.tree.clone();
                    let layers = tree_handle.borrow();
                    let shown = !hidden(layers.current(), &template.id);
                    (shown || layout_state.copies.contains_key(&id)).then(|| {
                        let mut node = template.clone();
                        node.id = id;
                        node
                    })
                })
                .collect::<Vec<_>>();
            let new = pending
                .iter()
                .any(|node| !window_state(cx).borrow().copies.contains_key(&node.id));
            let _copy = new.then(|| {
                tracing::info_span!("item-copy", slot = slot_label.as_str(), key = key.as_str())
                    .entered()
            });
            for node in pending {
                let previous = window_state(cx)
                    .borrow_mut()
                    .copies
                    .insert(node.id.clone(), node.clone());
                let _ = create_view(&node, None, window, cx);
                let changed = previous.as_ref().is_some_and(|old| old.props != node.props);
                if changed {
                    defer_props(&node.id, cx, tracing::Span::current());
                }
                children.push(node.id);
            }
        }
        // A pending new-item selection is consumed by the next change of
        // the items, and selects the first key that change adds.
        if keys != state.keys
            && window_state(cx)
                .borrow_mut()
                .item_new_pending
                .remove(&owner)
        {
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
                Some(copy) => select_new_item(cx, &owner, copy),
                None => tracing::debug!(tabs = %owner, "no new item to select"),
            }
        }
        state.keys = keys;

        let state_handle = window_state(cx);
        let mut layout_state = state_handle.borrow_mut();
        layout_state
            .item_children
            .borrow_mut()
            .insert(address.clone(), children);
        layout_state.item_states.insert(address, state);
    }
    let stale = window_state(cx)
        .borrow()
        .copies
        .keys()
        .filter(|id| !desired.contains(*id))
        .cloned()
        .collect::<Vec<_>>();
    for id in stale {
        drop_copy(cx, &id);
    }

    let state_handle = window_state(cx);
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
    if notify && before != *window_state(cx).borrow().item_children.borrow() {
        notify_layout(cx);
    }
}

/// The model of the item tabs `tabs`, and its hooks.
fn item_tabs_model(cx: &App, tabs: &NodeId) -> Option<(ItemTabsHooks, AnyEntity)> {
    let state_handle = window_state(cx);
    let layout_state = state_handle.borrow();
    let registry = cx.global::<Registry>();
    let hooks = registry.item_tabs.get(tabs)?.clone();
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    match item_model(registry, &layout_state, layers.current(), tabs, hooks.model) {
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
    let _window_scope = window_scope(window, cx);
    let _group = span.clone().entered();
    let Some((hooks, model)) = item_tabs_model(cx, tabs) else {
        return;
    };
    let address = (tabs.clone(), "children".to_owned());

    let state_handle = window_state(cx);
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
    let owner = window.window_handle().window_id();
    cx.defer(move |cx| {
        let _owner = owner_scope(owner, cx);
        if no_window(cx) {
            return;
        }

        let state_handle = window_state(cx);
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

fn close_item_clicked(tabs: &NodeId, key: &SharedString, window: &mut Window, cx: &mut App) {
    let _window_scope = window_scope(window, cx);
    let span = tracing::info_span!("item-close", tabs = %tabs, key = key.as_str());
    ask_item_model(tabs, span, false, window, cx, |hooks, model, window, cx| {
        let _window_scope = window_scope(window, cx);
        (hooks.close)(model, key, window, cx)
    });
}

fn new_item_clicked(tabs: &NodeId, window: &mut Window, cx: &mut App) {
    let _window_scope = window_scope(window, cx);
    let span = tracing::info_span!("item-new", tabs = %tabs);
    ask_item_model(tabs, span, true, window, cx, |hooks, model, window, cx| {
        let _window_scope = window_scope(window, cx);
        (hooks.new)(model, window, cx)
    });
}

/// Follows an item model's notify, inside the group of the click being
/// handled when that click asked this model.
fn item_model_notified(model: gpui::EntityId, window: &mut Window, cx: &mut App) {
    let _window_scope = window_scope(window, cx);
    let span = window_state(cx)
        .borrow()
        .item_group
        .as_ref()
        .filter(|group| group.model == model)
        .map(|group| group.span.clone());
    let _group = span.map(tracing::Span::entered);
    sync_items(window, cx, true);
    reconcile_containers(cx);
    window.refresh();
}

/// Selects `copy` in the item tabs `tabs`, as Zed activates a newly added item.
fn select_new_item(cx: &mut App, tabs: &NodeId, copy: NodeId) {
    let containers = window_state(cx).borrow().tabs.clone();
    let entity = containers
        .iter()
        .filter_map(WeakEntity::upgrade)
        .find(|entity| entity.read(cx).node == *tabs);
    if let Some(entity) = entity {
        entity.update(cx, |tabs, cx| {
            tabs.reselect = false;
            tabs.select(copy, cx);
        });
    }
}

fn model_name<M: 'static>() -> &'static str {
    type_name::<M>().rsplit("::").next().unwrap()
}

/// Returns the nearest ancestor's model, falling back to the window's.
pub fn context<M: 'static>(cx: &App, node: &str) -> Option<Entity<M>> {
    if no_window(cx) {
        tracing::info!("no window");
        return None;
    }
    let model = model_name::<M>();
    let mut from = String::from("none");
    let result = (|| {
        let state_handle = try_window_state(cx)?;
        let layout_state = state_handle.borrow();
        let tree_handle = layout_state.tree.clone();
        let layers = tree_handle.borrow();
        let tree = layers.current();
        let mut current =
            if let Some(copy) = layout_state.copies.keys().find(|id| id.as_str() == node) {
                template_id(copy)
            } else {
                NodeId::parse(node).ok()?
            };
        node_of(tree, &current)?;
        while let Some((parent, _, _, _)) = current_location(tree, &current) {
            if let Some(value) = layout_state
                .contexts
                .get(&parent)
                .and_then(|models| models.get(&TypeId::of::<M>()))
            {
                from = parent.to_string();
                return value.clone().downcast::<M>().ok();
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

fn operation_context_error(
    registry: &Registry,
    layout_state: &WindowState,
    operation: &Operation,
) -> Option<String> {
    match operation {
        Operation::Add { node, parent, .. } => context_rule_error(
            registry,
            layout_state,
            &node.id,
            &node.component,
            parent,
            false,
        ),
        Operation::Move { node, parent, .. } => {
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let component = component_of(layers.current(), node)?;
            context_rule_error(registry, layout_state, node, component, parent, true)
        }
        _ => None,
    }
}

fn context_rule_error(
    registry: &Registry,
    layout_state: &WindowState,
    node: &NodeId,
    component: &ComponentId,
    parent: &NodeId,
    subtree: bool,
) -> Option<String> {
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let tree = layers.current();
    // Let the tree report a duplicate ID; a new node has no descendants.
    if !subtree && node_of(tree, node).is_some() {
        return None;
    }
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
        tree: Option<&Tree>,
        node: &NodeId,
        component: &ComponentId,
        available: &BTreeSet<TypeId>,
        parent: &NodeId,
    ) -> Option<String> {
        if let Some(requirements) = registry.requirements.get(component) {
            for (model, name) in requirements {
                if !available.contains(model) {
                    return Some(format!(
                        "{node} requires a {name} model, and none is above {parent}"
                    ));
                }
            }
        }
        let tree = tree?;
        let mut available = available.clone();
        if let Some(providers) = registry.providers.get(component) {
            available.extend(providers.iter().map(|provider| provider.model));
        }
        tree.slots(node)
            .flat_map(|(_, children)| children)
            .find_map(|child| {
                missing(
                    registry,
                    Some(tree),
                    &child.id,
                    &child.component,
                    &available,
                    parent,
                )
            })
    }
    missing(
        registry,
        subtree.then_some(tree),
        node,
        component,
        &available,
        parent,
    )
}

fn slot_count_rule_error(
    registry: &Registry,
    layout_state: &WindowState,
    parent: &NodeId,
    slot: &SlotName,
    moving: Option<&NodeId>,
) -> Option<String> {
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let tree = layers.current();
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
    Some(format!(
        "{parent}.{slot} holds one node, and already holds {}",
        held.id
    ))
}

fn is_copy_id(value: &str) -> bool {
    value.split_once('@').is_some_and(|(template, key)| {
        NodeId::parse(template).is_ok() && NodeId::parse(key).is_ok()
    })
}

fn live_copy(cx: &App, value: &str) -> bool {
    try_window_state(cx).is_some_and(|state_handle| {
        let layout_state = state_handle.borrow();
        layout_state.copies.keys().any(|id| id.as_str() == value)
    })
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

fn excluded_destination(cx: &App, operation: &Operation) -> Option<Region> {
    let parent = match operation {
        Operation::Add { parent, .. } | Operation::Move { parent, .. } => parent,
        _ => return None,
    };
    side_bars::excluded_slot(side_bars::config(cx), parent.as_str())
}

fn check_shell_rules(extension: &str, cx: &mut App, operation: &Operation) -> bool {
    if let Some(node) = operation_copy(operation) {
        tracing::info!("{node} is a copy of an item slot");
        return false;
    }
    if let Operation::Add { parent, slot, .. } | Operation::Move { parent, slot, .. } = operation
        && is_bar(parent)
    {
        tracing::info!(parent = %parent, slot = %slot, "the bars take only items");
        return false;
    }

    if let Some(region) = excluded_destination(cx, operation) {
        tracing::info!(?region, reason = "region left out", "placement refused");
        return false;
    }
    let state_handle = window_state(cx);
    let layout_state = state_handle.borrow();
    let registry = cx.default_global::<Registry>();
    if let Operation::Move { node, .. } = operation
        && layout_state.cycle_drop.as_ref() == Some(node)
    {
        tracing::info!("moving a node onto itself would make a cycle");
        return false;
    }
    match operation {
        Operation::Add {
            node, parent, slot, ..
        } => {
            if let Some(reason) = slot_count_rule_error(registry, &layout_state, parent, slot, None)
            {
                tracing::info!("{reason}");
                return false;
            }

            let namespace = node.component.as_str().split('.').next();
            if namespace != Some(extension) && namespace != Some("yard") {
                tracing::info!(
                    node = %node.id,
                    component = %node.component,
                    extension = %extension,
                    "component is not in the extension's namespace",
                );
                return false;
            }
            if is_frame_component(&node.component) || is_frame_slot(parent, slot) {
                tracing::info!(
                    node = %node.id,
                    component = %node.component,
                    parent = %parent,
                    slot = %slot,
                    "the window's frame belongs to the shell",
                );
                return false;
            }
            if !registry.components.contains_key(&node.component) {
                tracing::info!(
                    node = %node.id,
                    component = %node.component,
                    "component is not registered",
                );
                return false;
            }
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            if let Some(parent_component) = component_of(tree, parent)
                && !registry
                    .components
                    .get(parent_component)
                    .is_some_and(|component| component.slots.contains(slot))
            {
                tracing::info!(
                    node = %node.id,
                    parent = %parent,
                    parent_component = %parent_component,
                    slot = %slot,
                    "parent component does not declare slot",
                );
                return false;
            }
            if let Some(reason) = operation_context_error(registry, &layout_state, operation) {
                tracing::info!("{reason}");
                return false;
            }
            true
        }
        Operation::Move {
            node,
            parent,
            slot,
            at,
        } => {
            if let Some(reason) =
                slot_count_rule_error(registry, &layout_state, parent, slot, Some(node))
            {
                tracing::info!("{reason}");
                return false;
            }
            if is_frame_node(node) || is_frame_slot(parent, slot) {
                tracing::info!(
                    node = %node,
                    parent = %parent,
                    slot = %slot,
                    index = %index_field(at),
                    "the window's frame belongs to the shell",
                );
                return false;
            }
            if layout_state.extension_root.as_ref() == Some(node) {
                tracing::info!(
                    node = %node,
                    parent = %parent,
                    slot = %slot,
                    index = %index_field(at),
                    "the root cannot be moved",
                );
                return false;
            }
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            if let Some(parent_component) = component_of(tree, parent)
                && !registry
                    .components
                    .get(parent_component)
                    .is_some_and(|component| component.slots.contains(slot))
            {
                tracing::info!(
                    node = %node,
                    parent = %parent,
                    parent_component = %parent_component,
                    slot = %slot,
                    "parent component does not declare slot",
                );
                return false;
            }
            if let Some(reason) = operation_context_error(registry, &layout_state, operation) {
                tracing::info!("{reason}");
                return false;
            }
            true
        }
        Operation::Remove { node } => {
            if is_frame_node(node) {
                tracing::info!(node = %node, "the window's frame belongs to the shell");
                return false;
            }
            if layout_state.extension_root.as_ref() == Some(node) {
                tracing::info!(node = %node, "the root cannot be removed");
                return false;
            }
            if let Some(reason) = required_rule_error(registry, &layout_state, operation) {
                tracing::info!("{reason}");
                return false;
            }
            true
        }
        Operation::SetHidden { node, .. } => {
            if is_frame_node(node) {
                tracing::info!(node = %node, "the window's frame belongs to the shell");
                return false;
            }
            if layout_state.extension_root.as_ref() == Some(node) {
                tracing::info!(node = %node, "the root cannot be hidden or shown");
                return false;
            }
            if let Some(reason) = required_rule_error(registry, &layout_state, operation) {
                tracing::info!("{reason}");
                return false;
            }
            true
        }
        Operation::SetProps { node, .. } => {
            if is_frame_node(node) {
                tracing::info!(node = %node, "the window's frame belongs to the shell");
                return false;
            }
            true
        }
    }
}

fn shell_rule_error(
    extension: &str,
    cx: &App,
    layout_state: &WindowState,
    operation: &Operation,
) -> Result<(), String> {
    if let Some(node) = operation_copy(operation) {
        return Err(format!("{node} is a copy of an item slot"));
    }
    if let Operation::Add { parent, .. } | Operation::Move { parent, .. } = operation
        && is_bar(parent)
    {
        return Err("the bars take only items".into());
    }

    if let Some(region) = excluded_destination(cx, operation) {
        return Err(format!("{region:?}: region left out"));
    }
    let registry = cx.global::<Registry>();
    match operation {
        Operation::Add {
            node, parent, slot, ..
        } => {
            if let Some(reason) = slot_count_rule_error(registry, layout_state, parent, slot, None)
            {
                return Err(reason);
            }

            let namespace = node.component.as_str().split('.').next();
            if namespace != Some(extension) && namespace != Some("yard") {
                return Err("component is not in the extension's namespace".into());
            }
            if is_frame_component(&node.component) || is_frame_slot(parent, slot) {
                return Err("the window's frame belongs to the shell".into());
            }
            if !registry.components.contains_key(&node.component) {
                return Err("component is not registered".into());
            }
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            if let Some(parent_component) = component_of(tree, parent)
                && !registry
                    .components
                    .get(parent_component)
                    .is_some_and(|component| component.slots.contains(slot))
            {
                return Err("parent component does not declare slot".into());
            }
            operation_context_error(registry, layout_state, operation).map_or(Ok(()), Err)
        }
        Operation::Move {
            node, parent, slot, ..
        } => {
            if let Some(reason) =
                slot_count_rule_error(registry, layout_state, parent, slot, Some(node))
            {
                return Err(reason);
            }
            if is_frame_node(node) || is_frame_slot(parent, slot) {
                return Err("the window's frame belongs to the shell".into());
            }
            if layout_state.extension_root.as_ref() == Some(node) {
                return Err("the root cannot be removed, moved, hidden, or shown".into());
            }
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            if let Some(parent_component) = component_of(tree, parent)
                && !registry
                    .components
                    .get(parent_component)
                    .is_some_and(|component| component.slots.contains(slot))
            {
                return Err("parent component does not declare slot".into());
            }
            operation_context_error(registry, layout_state, operation).map_or(Ok(()), Err)
        }
        Operation::Remove { node } | Operation::SetHidden { node, .. } => {
            if is_frame_node(node) {
                return Err("the window's frame belongs to the shell".into());
            }
            if layout_state.extension_root.as_ref() == Some(node) {
                return Err("the root cannot be removed, moved, hidden, or shown".into());
            }
            required_rule_error(registry, layout_state, operation).map_or(Ok(()), Err)
        }
        Operation::SetProps { node, .. } => {
            if is_frame_node(node) {
                return Err("the window's frame belongs to the shell".into());
            }
            Ok(())
        }
    }
}

/// Why a `hide` or `remove` would take a node of a required component off
/// screen, if it would. The default layout is not checked.
fn required_rule_error(
    registry: &Registry,
    layout_state: &WindowState,
    operation: &Operation,
) -> Option<String> {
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
    let tree_handle = layout_state.tree.clone();
    let layers = tree_handle.borrow();
    let tree = layers.current();
    let required = first_required(registry, tree, node_of(tree, node)?)?;
    Some(if &required.id == node {
        format!("{node} cannot be {verb}: it is required")
    } else {
        format!(
            "{node} cannot be {verb}: it holds the required node {}",
            required.id
        )
    })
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
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        tracing::info!(%file, "save skipped");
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
                let _ = extension.reveal_path(&data_dir, cx);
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
    if !registry.files.ready
        || !registry.urls.extensions_loaded
        || registry.files.pending.is_empty()
    {
        return;
    }
    drain_files(cx, true);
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
        let from = shown_layout(cx, window);
        let props_span = tracing::info_span!("layout-switch", from = from.as_str(), to = name);
        let _group = props_span.enter();
        if no_window(cx) {
            tracing::info!("no window");
            return;
        }
        if from.as_str() == name {
            let unavailable = window_state(cx).borrow_mut().unavailable_layout.take();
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
        let (before, before_props, before_components) = {
            let state_handle = window_state(cx);
            let mut layout_state = state_handle.borrow_mut();
            let before = layout_state
                .views
                .borrow()
                .iter()
                .map(|(id, view)| (id.clone(), view.entity_id()))
                .collect::<BTreeMap<_, _>>();
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let mut nodes = Vec::new();
            if let Some(root) = layers.current().root() {
                collect_nodes(layers.current(), root, &mut nodes);
            }
            let props = nodes
                .into_iter()
                .map(|node| (node.id, node.props))
                .collect::<BTreeMap<_, _>>();
            let components = before
                .keys()
                .filter_map(|id| {
                    node_of(layers.current(), &template_id(id))
                        .map(|node| (id.clone(), (node.component.clone(), node.extension.clone())))
                })
                .collect::<BTreeMap<_, _>>();
            // The main window reads its layers from its files; the copy
            // kept here is what the session saves for it.
            let operations = layout_state.saved_user_layer();
            layout_state
                .saved_layers
                .insert(from.to_string(), operations);
            (before, props, components)
        };
        let zoom_cleared;
        {
            let state_handle = window_state(cx);
            let mut layout_state = state_handle.borrow_mut();
            let registry = cx.default_global::<Registry>();
            layout_state.failed_views.clear();
            zoom_cleared = layout_state.zoomed.take().is_some();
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
            apply_named_layout(cx, named, &mut retired);
        }
        window_state(cx).borrow().tree.borrow_mut().set_default();
        let session_file = window_state(cx)
            .borrow()
            .session_layers
            .as_ref()
            .filter(|(_, given)| given.contains(name))
            .map(|(file, _)| file.clone());
        if let Some(file) = session_file {
            window_state(cx).borrow_mut().item_new_pending.clear();
            let saved = window_state(cx)
                .borrow()
                .saved_layers
                .get(name)
                .cloned()
                .unwrap_or_default();
            apply_session_layer(cx, &file, saved, &mut retired);
        } else if layout_path(cx.global::<Registry>(), &window_state(cx).borrow()).is_some() {
            restore(cx, &mut retired);
        } else {
            window_state(cx).borrow_mut().item_new_pending.clear();
            let saved = window_state(cx)
                .borrow()
                .saved_layers
                .get(name)
                .cloned()
                .unwrap_or_default();
            let _group = tracing::info_span!("layout-restore", layout = name).entered();
            apply_restored(cx, saved, &mut retired);
        }
        let (root, removed) = {
            let state_handle = window_state(cx);
            let layout_state = state_handle.borrow();
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            let removed = layout_state
                .views
                .borrow()
                .keys()
                .filter(|id| {
                    node_of(tree, &template_id(id)).is_none_or(|node| {
                        before_components.get(*id)
                            != Some(&(node.component.clone(), node.extension.clone()))
                    })
                })
                .cloned()
                .collect::<Vec<_>>();
            (tree.root().cloned(), removed)
        };
        for id in removed {
            drop_copy(cx, &id);
        }
        if let Some(root) = root {
            let _ = create_view(&root, None, window, cx);
        }
        let to_tell = {
            let state_handle = window_state(cx);
            let layout_state = state_handle.borrow();
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let mut nodes = Vec::new();
            if let Some(root) = layers.current().root() {
                collect_nodes(layers.current(), root, &mut nodes);
            }
            nodes
                .into_iter()
                .filter(|node| {
                    before.contains_key(&node.id) && before_props.get(&node.id) != Some(&node.props)
                })
                .map(|node| node.id)
                .collect::<Vec<_>>()
        };
        for node in to_tell {
            defer_props(&node, cx, props_span.clone());
        }
        sync_items(window, cx, false);
        reconcile_containers(cx);
        let focus_kept = focused.is_some_and(|node| {
            find_in_drawn(
                cx.global::<Registry>(),
                &window_state(cx).borrow(),
                cx,
                |shown| (shown == &node).then_some(()),
            )
            .is_some()
        });
        if !focus_kept && let Some(handle) = window_state(cx).borrow().root_focus_handle.clone() {
            handle.focus(window, cx);
        }
        let after = window_state(cx)
            .borrow()
            .views
            .borrow()
            .iter()
            .map(|(id, view)| (id.clone(), view.entity_id()))
            .collect::<BTreeMap<_, _>>();
        let kept = before
            .iter()
            .filter(|(id, entity)| after.get(*id) == Some(*entity))
            .count();
        let dropped = before.len() - kept;
        let created = after.len() - kept;
        tracing::debug!(kept, dropped, created, "switched");
        if zoom_cleared {
            state_changed(cx);
        }
        notify_layout(cx);
        super::session::layout_changed(cx);
        window.refresh();
        cx.refresh_windows();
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
        let _window_scope = window_scope(window, cx);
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
        let _window_scope = window_scope(window, cx);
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
        let _window_scope = window_scope(window, cx);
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
        let _window_scope = window_scope(window, cx);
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
        let _window_scope = window_scope(window, cx);
        run_op(
            &self.name,
            Some(window),
            cx,
            "add",
            node,
            |extension, id| {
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
            },
        );
    }

    /// Sets or clears keys on any node's props and tells its view.
    pub fn set_props(&self, cx: &mut App, node: &str, props: impl serde::Serialize) {
        let props = encode_props(props);
        run_op(&self.name, None, cx, "props", node, |_, node| {
            Ok(Operation::SetProps {
                node,
                props: props?,
            })
        });
    }

    /// Removes a non-root node and its subtree, dropping their views.
    pub fn remove(&self, cx: &mut App, node: &str) {
        run_op(&self.name, None, cx, "remove", node, |_, node| {
            Ok(Operation::Remove { node })
        });
    }

    /// Moves a non-root node with its subtree into a declared slot at `index`.
    pub fn move_node(&self, cx: &mut App, node: &str, parent: &str, slot: &str, index: usize) {
        self.move_to(cx, node, parent, slot, Position::Index(index));
    }

    /// Moves a non-root node with its subtree to a position in a declared slot.
    pub fn move_to(&self, cx: &mut App, node: &str, parent: &str, slot: &str, at: Position) {
        run_op(&self.name, None, cx, "move", node, |_, node| {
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

    /// Hides or shows any non-root node while retaining its view.
    pub fn set_hidden(&self, cx: &mut App, node: &str, hidden: bool) {
        set_hidden(&self.name, None, cx, node, hidden);
    }

    /// Zooms any shown non-root node without changing the layout tree.
    pub fn set_zoomed(&self, cx: &mut App, node: &str) {
        let _window_scope = selected_scope(cx);
        let _group = tracing::info_span!("zoom", node, extension = self.name.as_str()).entered();
        if no_window(cx) {
            tracing::info!("no window");
            return;
        }
        if is_copy_id(node) || live_copy(cx, node) {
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

        let state_handle = window_state(cx);
        if let Some(reason) = zoom_refusal(&state_handle.borrow(), &id) {
            tracing::info!("{reason}");
            return;
        }
        let previous = state_handle.borrow_mut().zoomed.replace(id.clone());
        if let Some(previous) = &previous
            && *previous != id
        {
            tracing::debug!(previous = %previous, "replaced");
        }
        tracing::debug!(node, "zoomed");
        cx.refresh_windows();
        if previous.as_ref() != Some(&id) {
            view_state_changed(cx);
        }
    }

    /// Restores the tree with its existing views, shares, and tab selection.
    pub fn zoom_out(&self, cx: &mut App) {
        let _window_scope = selected_scope(cx);
        let _group = tracing::info_span!("zoom-out", extension = self.name.as_str()).entered();
        if no_window(cx) {
            tracing::info!("no window");
            return;
        }
        let Some(node) = window_state(cx).borrow_mut().zoomed.take() else {
            tracing::debug!("nothing zoomed");
            return;
        };
        tracing::debug!(node = %node, "zoomed out");
        cx.refresh_windows();
        view_state_changed(cx);
    }

    /// Drops runtime operations and reconciles the default tree and view state.
    pub fn reset_layout(&self, window: &mut Window, cx: &mut App) {
        let _window_scope = window_scope(window, cx);
        let props_span = tracing::info_span!("layout-reset", extension = self.name.as_str());
        let _group = props_span.enter();
        if no_window(cx) {
            tracing::info!("no window");
            return;
        }
        window_state(cx).borrow_mut().item_new_pending.clear();
        let (added, before_props) = {
            let state_handle = window_state(cx);
            let layout_state = state_handle.borrow();
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let added: BTreeSet<_> = layers
                .user_layer()
                .iter()
                .filter_map(|op| match op {
                    Operation::Add { node, .. } => Some(node.id.clone()),
                    _ => None,
                })
                .collect();
            let mut before = Vec::new();
            if let Some(root) = layers.current().root() {
                collect_nodes(layers.current(), root, &mut before);
            }
            let before_props: BTreeMap<NodeId, Props> = before
                .into_iter()
                .map(|node| (node.id, node.props))
                .collect();
            (added, before_props)
        };
        let zoomed = {
            let state_handle = window_state(cx);
            let mut state = state_handle.borrow_mut();
            let zoomed = state.zoomed.take();
            let has_applied = !state.tree.borrow().user_layer().is_empty();
            if !has_applied && state.kept_operations.is_empty() {
                state.tree.borrow_mut().reset();
                drop(state);
                if let Some(node) = zoomed {
                    tracing::debug!(node = %node, "zoom cleared");
                    state_changed(cx);
                    cx.refresh_windows();
                }
                return;
            }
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
            zoomed
        };
        let (root, kept, dropped) = {
            let state_handle = window_state(cx);
            let mut layout_state = state_handle.borrow_mut();
            layout_state.failed_views.clear();
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            let removed: Vec<_> = layout_state
                .views
                .borrow()
                .keys()
                .filter(|id| added.contains(*id) || component_of(tree, &template_id(id)).is_none())
                .cloned()
                .collect();
            let mut dropped = Vec::new();
            for id in removed {
                let view = layout_state.forget_node(&id);
                dropped.push((id, view));
            }
            let kept: BTreeSet<_> = layout_state.views.borrow().keys().cloned().collect();
            (tree.root().cloned(), kept, dropped)
        };
        for (id, view) in dropped {
            drop(view);
            tracing::debug!(node = %id, "view dropped");
        }
        if let Some(root) = root {
            let _ = create_view(&root, None, window, cx);
        }
        let to_tell: Vec<NodeId> = {
            let state_handle = window_state(cx);
            let layout_state = state_handle.borrow();
            let tree_handle = layout_state.tree.clone();
            let layers = tree_handle.borrow();
            let tree = layers.current();
            let mut after = Vec::new();
            if let Some(root) = tree.root() {
                collect_nodes(tree, root, &mut after);
            }
            after
                .into_iter()
                .filter(|node| {
                    kept.contains(&node.id) && before_props.get(&node.id) != Some(&node.props)
                })
                .map(|node| node.id)
                .collect()
        };
        for node in to_tell {
            defer_props(&node, cx, props_span.clone());
        }
        sync_items(window, cx, false);
        let (splits, tabs) = {
            let state_handle = window_state(cx);
            let mut layout_state = state_handle.borrow_mut();
            layout_state
                .splits
                .retain(|split| split.upgrade().is_some());
            layout_state.tabs.retain(|tabs| tabs.upgrade().is_some());
            (layout_state.splits.clone(), layout_state.tabs.clone())
        };
        for split in splits {
            // Deferred props delivery restores the reset shares and sizes.
            let _ = split.update(cx, |split, cx| {
                split.shown_nodes.clear();
                split.shown_shares = Rc::new(RefCell::new(Vec::new()));
                split.shown_given.clear();
                split.reconcile(cx, Emptiness::Remembered);
            });
        }
        for tabs in tabs {
            let _ = tabs.update(cx, |tabs, cx| {
                tabs.choose_first(cx);
            });
        }
        if zoomed.is_some() {
            state_changed(cx);
        }
        cx.refresh_windows();
        save(cx);
        notify_layout(cx);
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
                    let _window_scope = window_scope(window, cx);
                    let entity = entity.clone().downcast::<M>().expect("declared item model");
                    entity.update(cx, |model, cx| model.close_item(key, window, cx));
                }),
                new: Rc::new(|entity, window, cx| {
                    let _window_scope = window_scope(window, cx);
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
                    let _window_scope = window_scope(window, cx);
                    let entity = entity.clone().downcast::<M>().expect("declared item model");
                    let window = window.window_handle();
                    cx.observe(&entity, move |entity, cx| {
                        let model = entity.entity_id();
                        let _ = window.update(cx, |_, window, cx| {
                            let _window_scope = window_scope(window, cx);
                            item_model_notified(model, window, cx);
                        });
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
                    Some((view.title(cx), view.icon(cx)))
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
                let _window_scope = window_scope(window, cx);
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
                window_state(cx)
                    .borrow_mut()
                    .tellers
                    .insert(node.id.clone(), teller);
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
        if window_state(cx).borrow_mut().default_fixed {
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
        let state_handle = window_state(cx);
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
        if let Some(reason) =
            context_rule_error(registry, &layout_state, &id, &component, &parent, false)
        {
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
        if window_state(cx).borrow_mut().default_fixed {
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
            &window_state(cx).borrow(),
            &parent,
            &slot,
            None,
        ) {
            tracing::info!("{reason}");
            return;
        }
        if let Some(reason) = context_rule_error(
            cx.global::<Registry>(),
            &window_state(cx).borrow(),
            &id,
            &component,
            &parent,
            false,
        ) {
            tracing::info!("{reason}");
            return;
        }
        let _ = window_state(cx)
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
            );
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
            layer.update(cx, |layer, cx| layer.show_toast(toast, cx));
        }
    }

    /// Closes the toast in this window, if one is shown.
    pub fn hide_toast(&self, window: &mut Window, cx: &mut App) {
        let _window_scope = window_scope(window, cx);
        if let Some(layer) = toast_layer(window, cx) {
            layer.update(cx, |layer, cx| {
                layer.hide_toast(yard_ui::ToastHideReason::HideToast, cx)
            });
        }
    }

    /// Toggles a modal of type `V` in the window's modal layer.
    pub fn toggle_modal<V: yard_ui::ModalView>(
        &self,
        window: &mut Window,
        cx: &mut App,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) {
        let _window_scope = window_scope(window, cx);
        let Some(layer) = modal_layer(window, cx) else {
            return;
        };
        // An open item popup never stays above a modal.
        items::close_popup(window, cx, "modal opened", items::Refocus::Stay);
        layer.update(cx, |layer, cx| {
            layer.toggle_modal(window, cx, build);
        });
    }

    /// Closes the active modal in the window's modal layer, if one is open.
    pub fn hide_modal(&self, window: &mut Window, cx: &mut App) {
        let _window_scope = window_scope(window, cx);
        let Some(layer) = modal_layer(window, cx) else {
            return;
        };
        layer.update(cx, |layer, cx| {
            layer.hide_modal(yard_ui::ModalHideReason::HideModal, window, cx);
        });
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
    let _window_scope = window_context(window, cx);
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
    let _window_scope = window_context(window, cx);
    toast_layer(window, cx).is_some_and(|layer| layer.read(cx).has_active_toast())
}

/// Returns the number of toasts waiting behind the visible toast in this window.
pub fn toast_waiting_count(window: &Window, cx: &App) -> usize {
    toast_layer(window, cx).map_or(0, |layer| layer.read(cx).waiting_count())
}

fn modal_layer(window: &Window, cx: &App) -> Option<Entity<yard_ui::ModalLayer>> {
    let _window_scope = window_context(window, cx);
    let shell = window.root::<Shell>().flatten()?;
    Some(shell.read(cx).modal_layer.clone())
}

/// Returns whether the window's modal layer currently shows a modal.
pub fn has_modal(window: &Window, cx: &App) -> bool {
    let _window_scope = window_context(window, cx);
    modal_layer(window, cx).is_some_and(|layer| layer.read(cx).has_active_modal())
}

/// The window's root view, owning its layout state and node views.
pub struct Shell {
    state: Rc<RefCell<WindowState>>,
    handle: FocusHandle,
    root: Option<AnyView>,
    modal_layer: Entity<yard_ui::ModalLayer>,
    toast_layer: Entity<yard_ui::ToastLayer>,
    last_focused: Option<NodeId>,
    _drag_escape: Subscription,
    _focus_lost: Subscription,
    _activation: Subscription,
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
        if pages::top(cx, id).is_some() && inside(pages::container(cx, id)) {
            return Some(target);
        }
        // Left and right side bars. The region handles only start tab traversal.
        if [2, 4]
            .into_iter()
            .any(|index| side_bars::region_focus(cx, id, index).is_some_and(inside))
        {
            return Some(target);
        }
        let node = node_containing_focus(&target, window, cx)?;
        let state = self.state.borrow();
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
        let _window_scope = window_context(window, cx);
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
    create_shell(window, cx, None, None)
}

/// Creates a shell with the title override supplied in the window's creation options.
#[doc(hidden)]
pub fn new_shell_with_title(
    window: &mut Window,
    cx: &mut App,
    title: Option<SharedString>,
) -> Entity<Shell> {
    create_shell(window, cx, None, title)
}

fn request_window_close(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    if let Some(hook) = cx.try_global::<CloseRequestHook>() {
        (hook.close_window)(handle, cx);
        return;
    }

    let group = tracing::info_span!("window-close-request", window = handle.window_id().as_u64());
    group.in_scope(|| tracing::debug!("close requested"));
    window
        .spawn(cx, async move |cx| {
            async move {
                let removed = cx.update(|window, cx| {
                    tracing::debug!("removing the window");
                    pages::close_window(window, cx);
                    window.remove_window();
                });
                if removed.is_err() {
                    tracing::debug!("already closed");
                }
            }
            .instrument(group)
            .await
        })
        .detach();
}

/// The shell of a window recreated from the session: as `new_shell`, but
/// showing the window's named layout with its user layers.
pub fn new_session_shell(
    window: &mut Window,
    cx: &mut App,
    saved: &SessionWindow,
) -> Entity<Shell> {
    create_shell(window, cx, Some(saved), None)
}

fn create_shell(
    window: &mut Window,
    cx: &mut App,
    saved: Option<&SessionWindow>,
    opening_title: Option<SharedString>,
) -> Entity<Shell> {
    init(cx);
    refresh_always_on_top_menus(cx, Some(window));
    if let Some(provider) = cx.try_global::<TitleMenuProvider>() {
        (provider.window_activated)(window, cx);
    }
    let id = window.window_handle().window_id();
    let owned_state = {
        let registry = cx.default_global::<Registry>();
        let mut default = registry.default.borrow_mut();
        if !registry.ever_opened {
            default.default_fixed = true;
        }
        let mut state = WindowState::new(default.tree.borrow().current().clone());
        state.extension_root = default.extension_root.clone();
        if !registry.ever_opened {
            state.zoomed = default.zoomed.clone();
        }
        state.startup_tree = state.tree.borrow().current().clone();
        state.tree.borrow_mut().set_default();
        state.default_fixed = true;
        state.main = registry.windows.is_empty();
        Rc::new(RefCell::new(state))
    };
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
        registry.windows.insert(id, Rc::downgrade(&owned_state));
        registry.ever_opened = true;
        remember_active(registry, id);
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
        Some(saved) => restore_session(cx, saved),
        None => restore(cx, &mut RetiredReplay::default()),
    };
    owned_state.borrow_mut().pending_states = pending_states;
    let (frame_root, ext_root) = {
        let state = owned_state.borrow();
        (
            state.tree.borrow().current().root().cloned(),
            state.extension_root.clone(),
        )
    };
    let _group = tracing::info_span!("shell-create",
        root = %ext_root.as_ref().map_or("none", NodeId::as_str), window = id.as_u64())
    .entered();
    if ext_root.is_none() {
        tracing::info!("no root placed; the window shows the background");
    }
    let root = frame_root.and_then(|node| create_view(&node, None, window, cx));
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
    sync_items(window, cx, false);
    if restored || before_items != *owned_state.borrow().item_children.borrow() {
        notify_layout(cx);
    }
    reconcile_containers(cx);
    // The saved tabs are given once the window's views and item copies
    // exist, also to a container a zoom keeps from being drawn; a tab that
    // has none yet waits for its container's first layout.
    let tabs = owned_state.borrow().tabs.clone();
    for tabs in tabs {
        let _ = tabs.update(cx, |tabs, cx| {
            if tabs.pending.is_some() {
                let nodes = tabs.shown(cx, Emptiness::Ask);
                tabs.give_pending(&nodes, false);
            }
        });
    }
    state_changed(cx);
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
    cx.new(|cx| {
        let handle = cx.focus_handle();
        owned_state.borrow_mut().root_focus_handle = Some(handle.clone());
        let modal_layer = cx.new(|_| yard_ui::ModalLayer::new().with_focus_fallback(&handle));
        if window.focused(cx).is_none() {
            handle.focus(window, cx);
        }
        Shell {
            state: owned_state,
            handle,
            root,
            modal_layer,
            toast_layer,
            last_focused: None,
            _item_subscriptions: item_subscriptions,
            _session_bounds: cx.observe_window_bounds(window, |shell: &mut Shell, window, cx| {
                let confirmed = std::mem::take(&mut shell.state.borrow_mut().fullscreen_confirmed);
                super::session::bounds_changed(window, cx, confirmed);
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
                side_bars::forget(cx, id);
                items::forget(cx, id);
                pages::forget(cx, id);
                cx.global::<Registry>()
                    .active_history
                    .borrow_mut()
                    .retain(|known| *known != id);
                shell._item_subscriptions.borrow_mut().clear();
                shell.root.take();
                let views = std::mem::take(&mut *shell.state.borrow().views.borrow_mut());
                for (node, view) in views {
                    drop(view);
                    tracing::debug!(node = %node, "view dropped");
                }
                refresh_always_on_top_menus(cx, None);
            }),
            _activation: cx.observe_window_activation(window, |_, window, cx| {
                items::window_activation_changed(window, cx);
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
            _drag_escape: cx.intercept_keystrokes(move |event, window, cx| {
                if event.keystroke.key == "escape"
                    && window.window_handle().window_id() == id
                    && session_window_state(cx, id)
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
    })
}

fn restore(cx: &mut App, retired: &mut RetiredReplay) -> bool {
    window_state(cx).borrow_mut().item_new_pending.clear();
    let Some(path) = layout_path(cx.global::<Registry>(), &window_state(cx).borrow()) else {
        return false;
    };
    let _group = tracing::info_span!("layout-restore", file = %path.display()).entered();
    read_layout_file(cx, &path).is_some_and(|operations| apply_restored(cx, operations, retired))
}

fn read_layout_file(cx: &App, path: &Path) -> Option<Vec<Operation>> {
    let loaded = load_saved(path);
    record_saved_file(cx, path, &loaded);
    if loaded.status == LoadStatus::Missing {
        tracing::debug!("no saved layout");
    }
    loaded.value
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
fn apply_restored(cx: &mut App, operations: Vec<Operation>, retired: &mut RetiredReplay) -> bool {
    let state = window_state(cx);
    state.borrow_mut().failed_views.clear();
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
                let _ =
                    apply_replayed_operation(cx, &state, &named.extension, operation, &mut retired);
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
    cx: &mut App,
    file: &Path,
    operations: Vec<Operation>,
    retired: &mut RetiredReplay,
) -> bool {
    let _group = tracing::info_span!("layout-restore", file = %file.display()).entered();
    apply_restored(cx, operations, retired)
}

/// Shows the session's named layout with its user layers in the window
/// being created, in place of the main window's files.
fn restore_session(cx: &mut App, saved: &SessionWindow) -> bool {
    window_state(cx).borrow_mut().item_new_pending.clear();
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
    if window_state(cx).borrow().main {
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
        let state_handle = window_state(cx);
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
            let state_handle = window_state(cx);
            let layout_state = state_handle.borrow();
            *layout_state.tree.borrow_mut() = Layers::new(layout_state.startup_tree.clone());
        }
        apply_named_layout(cx, named, &mut retired);
        window_state(cx).borrow().tree.borrow_mut().set_default();
    }
    let operations = saved.layers.get(shown).cloned().unwrap_or_default();
    apply_session_layer(cx, &saved.file, operations, &mut retired)
}

#[derive(Default)]
struct ExtensionStores {
    dir: Option<PathBuf>,
    extensions: BTreeMap<String, ExtensionStore>,
    no_folder_logged: bool,
    quitting: bool,
}

impl Global for ExtensionStores {}

#[derive(Default)]
struct ExtensionStore {
    values: StoreValues,
    burst: Option<StateSaveBurst>,
    continuation: Option<StateSaveBurst>,
    save_task: Option<gpui::Task<()>>,
    revision: u64,
    written: Arc<Mutex<u64>>,
}

/// Sets the folder used to load and persist extension values.
pub fn set_store_dir(cx: &mut App, dir: PathBuf) {
    cx.default_global::<SavedFiles>();
    let stores = cx.default_global::<ExtensionStores>();
    if stores.dir.is_some() || !stores.extensions.is_empty() {
        log::error!("the store folder must be set once before any extension store is read");
        return;
    }
    stores.dir = Some(dir);
    cx.on_app_quit(|cx| {
        let stores = cx.global_mut::<ExtensionStores>();
        stores.quitting = true;
        let names = stores
            .extensions
            .iter_mut()
            .filter_map(|(name, store)| {
                store.save_task.take();
                let pending = match store.written.try_lock() {
                    Ok(written) => store.revision > *written,
                    Err(std::sync::TryLockError::Poisoned(error)) => {
                        store.revision > *error.into_inner()
                    }
                    // The background save may still succeed. Check again after it finishes.
                    Err(std::sync::TryLockError::WouldBlock) => true,
                };
                pending.then(|| name.clone())
            })
            .collect::<Vec<_>>();
        let writes = names
            .iter()
            .map(|name| write_store_file(cx, name, StateSaveReason::Quit))
            .collect::<Vec<_>>();
        async move {
            for write in writes {
                write.await;
            }
        }
    })
    .detach();
}

fn valid_store_key(key: &str) -> bool {
    if key.is_empty() {
        tracing::info!(reason = "empty key", "refused");
        return false;
    }
    true
}

fn extension_store<'a>(cx: &'a mut App, name: &str) -> &'a mut ExtensionStore {
    let stores = cx.default_global::<ExtensionStores>();
    if !stores.extensions.contains_key(name) {
        let values = if let Some(dir) = &stores.dir {
            let path = dir.join(format!("{name}.json"));
            read_store_file(cx, name, &path)
        } else {
            if !std::mem::replace(&mut stores.no_folder_logged, true) {
                tracing::debug!("no store folder");
            }
            StoreValues::new()
        };
        cx.global_mut::<ExtensionStores>().extensions.insert(
            name.into(),
            ExtensionStore {
                values,
                ..Default::default()
            },
        );
    }
    cx.global_mut::<ExtensionStores>()
        .extensions
        .get_mut(name)
        .expect("store is loaded")
}

fn read_store_file(cx: &App, name: &str, path: &Path) -> StoreValues {
    let _group =
        tracing::info_span!("store-read", extension = name, file = %path.display()).entered();
    let loaded = load_store(path);
    record_saved_file(cx, path, &loaded);
    if loaded.status == LoadStatus::Missing {
        tracing::debug!("no saved values");
    }
    if let Some(values) = &loaded.value {
        tracing::debug!(keys = values.len(), "read");
    }
    loaded.value.unwrap_or_default()
}

fn store_changed(cx: &mut App, name: &str) {
    let now = cx.background_executor().now();
    let stores = cx.global_mut::<ExtensionStores>();
    if stores.quitting || stores.dir.is_none() {
        return;
    }
    let store = stores.extensions.get_mut(name).expect("store is loaded");
    store.revision += 1;
    store.burst = Some(StateSaveBurst::changed(
        now,
        store.burst,
        &mut store.continuation,
    ));
    if store.save_task.is_some() {
        return;
    }

    let extension = name.to_owned();
    let task = cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        while let Some(burst) = wait_for_save(&executor, || {
            cx.update(|cx| cx.global::<ExtensionStores>().extensions[&extension].burst)
        })
        .await
        {
            let write = cx.update(|cx| {
                let store = extension_store(cx, &extension);
                store.burst = None;
                store.continuation = (burst.deadline() < burst.quiet_until).then_some(burst);
                write_store_file(cx, &extension, StateSaveReason::Change)
            });
            write.await;
        }
        cx.update(|cx| {
            if let Some(task) = extension_store(cx, &extension).save_task.take() {
                task.detach();
            }
        });
    });
    extension_store(cx, name).save_task = Some(task);
}

fn write_store_file(cx: &mut App, name: &str, reason: StateSaveReason) -> gpui::Task<()> {
    let stores = cx.global_mut::<ExtensionStores>();
    let path = stores
        .dir
        .as_ref()
        .expect("store folder is set")
        .join(format!("{name}.json"));
    let store = stores.extensions.get_mut(name).expect("store is loaded");
    let revision = store.revision;
    let written = store.written.clone();
    let values = store.values.clone();
    let extension = name.to_owned();
    let keys = values.len();
    let save_group =
        move || tracing::info_span!("store-save", extension, keys, reason = reason.as_str());
    if skip_saved_file(cx, &path, &save_group) {
        return gpui::Task::ready(());
    }
    let group = (reason == StateSaveReason::Change).then(&save_group);
    cx.background_executor().spawn(async move {
        let mut written = written.lock().unwrap_or_else(PoisonError::into_inner);
        if *written >= revision {
            return;
        }
        let _group = group.unwrap_or_else(save_group).entered();
        let text = encode_store(&values);
        if write_atomic(&path, text.as_bytes()).is_ok() {
            *written = revision;
            tracing::debug!("saved");
        }
    })
}

const STATE_SAVE_DELAY: Duration = Duration::from_millis(300);
const STATE_SAVE_MAX_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
struct StateSaveBurst {
    first: Instant,
    quiet_until: Instant,
}

impl StateSaveBurst {
    fn changed(now: Instant, burst: Option<Self>, continuation: &mut Option<Self>) -> Self {
        let first = burst.map_or_else(
            || {
                // A capped burst can continue across its save. Anchor the next
                // cap to the preceding one while changes are still arriving.
                continuation
                    .take()
                    .filter(|burst| now < burst.quiet_until)
                    .map_or(now, Self::deadline)
            },
            |burst| burst.first,
        );
        Self {
            first,
            quiet_until: now + STATE_SAVE_DELAY,
        }
    }

    fn deadline(self) -> Instant {
        self.quiet_until.min(self.first + STATE_SAVE_MAX_WAIT)
    }
}

async fn wait_for_save(
    executor: &gpui::BackgroundExecutor,
    mut pending: impl FnMut() -> Option<StateSaveBurst>,
) -> Option<StateSaveBurst> {
    while let Some(burst) = pending() {
        let delay = burst.deadline().saturating_duration_since(executor.now());
        if delay.is_zero() {
            return Some(burst);
        }
        executor.timer(delay).await;
    }
    None
}

#[derive(Default)]
struct StateFile {
    path: PathBuf,
    pending: VecDeque<WindowStates>,
    windows: Vec<gpui::AnyWindowHandle>,
    closing: Option<gpui::WindowId>,
    last_closed: RefCell<Option<WindowStates>>,
    quitting: bool,
    burst: Option<StateSaveBurst>,
    continuation: Option<StateSaveBurst>,
    save_task: Option<gpui::Task<()>>,
    writing: bool,
    sequence: u64,
    written: Arc<Mutex<u64>>,
}

impl Global for StateFile {}

/// Reads the node states for startup and saves to the same file at quit.
pub fn set_state_file(cx: &mut App, file: PathBuf) {
    cx.default_global::<SavedFiles>();
    let first = cx.try_global::<StateFile>().is_none();
    let pending = read_state_file(cx, &file);
    let state_file = cx.default_global::<StateFile>();
    state_file.path = file;
    state_file.pending = pending.into();
    if first {
        cx.on_app_quit(|cx| {
            let write = flush_state_file(cx);
            async move {
                if let Some(write) = write {
                    write.await;
                }
            }
        })
        .detach();
    }
}

/// The calling view's state changed: save the states soon.
pub fn state_changed(cx: &mut App) {
    tracing::trace!("state changed");
    if cx
        .try_global::<StateFile>()
        .is_some_and(|file| !file.quitting && file.last_closed.borrow().is_none())
    {
        queue_state_save(cx);
    }
}

/// Schedules a state save for the kept window when the app stays alive.
pub fn save_closed_window_state(cx: &mut App) {
    if cx
        .try_global::<StateFile>()
        .is_some_and(|file| !file.quitting && file.last_closed.borrow().is_some())
    {
        queue_state_save(cx);
    }
}

fn queue_state_save(cx: &mut App) {
    let now = cx.background_executor().now();
    let file = cx.global_mut::<StateFile>();
    if file.writing && file.burst.is_none() {
        tracing::debug!("state save queued");
    }
    file.burst = Some(StateSaveBurst::changed(
        now,
        file.burst,
        &mut file.continuation,
    ));
    if file.save_task.is_none() {
        let task = cx.spawn(async |cx| {
            let executor = cx.background_executor().clone();
            while let Some(burst) =
                wait_for_save(&executor, || cx.update(|cx| cx.global::<StateFile>().burst)).await
            {
                let write = cx.update(|cx| {
                    let file = cx.global_mut::<StateFile>();
                    file.burst = None;
                    file.continuation = (burst.deadline() < burst.quiet_until).then_some(burst);
                    file.writing = true;
                    write_state_file(cx, StateSaveReason::Change)
                });
                write.await;
                cx.update(|cx| cx.global_mut::<StateFile>().writing = false);
            }
            cx.update(|cx| {
                if let Some(task) = cx.global_mut::<StateFile>().save_task.take() {
                    task.detach();
                }
            });
        });
        cx.global_mut::<StateFile>().save_task = Some(task);
    }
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

fn state_window_opened(
    cx: &mut App,
    handle: gpui::AnyWindowHandle,
    from_session: bool,
    main: bool,
) -> WindowStates {
    if cx.try_global::<StateFile>().is_none() {
        return WindowStates::new();
    }
    let state_file = cx.global_mut::<StateFile>();
    let last_closed = state_file.last_closed.get_mut().take();
    let pending = if from_session {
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

fn close_session_window(cx: &mut App, id: gpui::WindowId) {
    if cx.try_global::<StateFile>().is_some() {
        let state_file = cx.global_mut::<StateFile>();
        if !state_file.quitting {
            state_file.windows.retain(|window| window.window_id() != id);
            state_file.closing = Some(id);
        }
        super::session::window_closed(cx, id);
        let file = cx.global_mut::<StateFile>();
        file.closing = None;
        if file.last_closed.get_mut().is_some() {
            file.burst = None;
            file.continuation = None;
            if !file.writing {
                file.save_task.take();
            }
        } else {
            state_changed(cx);
        }
    } else {
        super::session::window_closed(cx, id);
    }
}

fn capture_kept_window(cx: &App, id: gpui::WindowId, state: &Rc<RefCell<WindowState>>) {
    let Some(state_file) = cx
        .try_global::<StateFile>()
        .filter(|file| file.closing == Some(id))
    else {
        return;
    };
    // The view is going away, but another window can open before quit.
    // Keep its state without opening a save group until there is a write.
    let saved = StateCapture::prepare(cx, id, state.clone()).read(cx);
    *state_file.last_closed.borrow_mut() = Some(saved);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StateSaveReason {
    Change,
    Quit,
}

impl StateSaveReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Change => "change",
            Self::Quit => "quit",
        }
    }
}

fn flush_state_file(cx: &mut App) -> Option<gpui::Task<()>> {
    let file = cx.global_mut::<StateFile>();
    if std::mem::replace(&mut file.quitting, true) {
        return None;
    }
    // Dropping the worker also cancels its timer if a save is waiting.
    file.save_task.take();
    file.burst = None;
    Some(write_state_file(cx, StateSaveReason::Quit))
}

fn write_state_file(cx: &mut App, reason: StateSaveReason) -> gpui::Task<()> {
    let path = cx.global::<StateFile>().path.clone();
    if skip_saved_file(cx, &path, || {
        tracing::info_span!("state-save", reason = reason.as_str())
    }) {
        return gpui::Task::ready(());
    }
    let state_file = cx.global_mut::<StateFile>();
    let handles = if reason == StateSaveReason::Quit {
        std::mem::take(&mut state_file.windows)
    } else {
        state_file.windows.clone()
    };
    state_file.sequence += 1;
    let sequence = state_file.sequence;
    let written = state_file.written.clone();
    let last_closed = if reason == StateSaveReason::Quit {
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
    cx.background_executor().spawn(
        async move {
            let mut written = written.lock().unwrap_or_else(PoisonError::into_inner);
            if *written > sequence {
                tracing::debug!("skipped: a newer state save is written");
                return;
            }
            let text = state_format::encode(&states);
            if write_atomic(&path, text.as_bytes()).is_ok() {
                *written = sequence;
                tracing::debug!("saved");
            }
        }
        .instrument(group),
    )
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

fn restore_view_state(node: &Node, view: &AnyView, window: &mut Window, cx: &mut App) {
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
fn register_shell_states(cx: &mut App) {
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
    } else if state.views_created && !state.views.borrow().contains_key(id) {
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
fn view_state_changed(cx: &mut App) {
    if selected_window(cx).is_some() {
        state_changed(cx);
    }
}

fn session_window_state(cx: &App, id: gpui::WindowId) -> Option<Rc<RefCell<WindowState>>> {
    cx.try_global::<Registry>()?.windows.get(&id)?.upgrade()
}

pub(super) fn window_placement(window: &Window, cx: &App) -> Option<Rc<WindowPlacement>> {
    session_window_state(cx, window.window_handle().window_id())
        .map(|state| state.borrow().placement.clone())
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
    let Some(state) = session_window_state(cx, id) else {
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
    let Some(state) = session_window_state(cx, id) else {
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
    let Some(state) = session_window_state(cx, window.window_handle().window_id()) else {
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
    state.placement.fullscreen_target.set(None);
    // Only the notification below may record an inactive window's new state.
    state.fullscreen_confirmed = result != "unconfirmed";
    drop(state);
    pending.group.in_scope(|| {
        // A fullscreen state change can occur without a resize notification.
        if result != "unconfirmed" {
            window.bounds_changed(cx);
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
    let state_handle = session_window_state(cx, id)?;
    let (layout, layers) = {
        let state = state_handle.borrow();
        let layout = state.shown_layout.to_string();
        let mut layers = state.saved_layers.clone();
        layers.insert(layout.clone(), state.saved_user_layer());
        (state.unavailable_layout.clone().unwrap_or(layout), layers)
    };
    // During the close callback the session asks for layers only if it is keeping this window.
    capture_kept_window(cx, id, &state_handle);
    Some((layout, layers))
}

fn create_view(
    node: &Node,
    parent: Option<(&NodeId, &ComponentId, &[SlotName], &SlotName)>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyView> {
    let _window_scope = window_scope(window, cx);
    if parent.is_some_and(|(owner, _, _, slot)| {
        cx.global::<Registry>()
            .item_slots
            .contains_key(&(owner.clone(), slot.to_string()))
    }) || window_state(cx).borrow().failed_views.contains(&node.id)
    {
        return None;
    }
    let kept = window_state(cx)
        .borrow()
        .views
        .borrow()
        .get(&node.id)
        .cloned();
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
        window_state(cx)
            .borrow_mut()
            .failed_views
            .insert(node.id.clone());
        log::error!(
            "node {} is placed in slot {} not declared by parent component {}",
            node.id,
            slot,
            component
        );
        return None;
    }
    let (component, children, slots) = {
        let state_handle = window_state(cx);
        let layout_state = state_handle.borrow();
        let registry = cx.default_global::<Registry>();
        let component = registry.components.get(&node.component).cloned();
        let children = layout_state
            .tree
            .borrow()
            .current()
            .slots(&node.id)
            .map(|(slot, nodes)| (slot.clone(), nodes.to_vec()))
            .collect::<Vec<_>>();
        let slots = Slots {
            node: node.id.clone(),
            tree: layout_state.tree.clone(),
            views: layout_state.views.clone(),
            items: layout_state.item_children.clone(),
        };
        (component, children, slots)
    };
    let Some(component) = component else {
        window_state(cx)
            .borrow_mut()
            .failed_views
            .insert(node.id.clone());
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
            window_state(cx)
                .borrow_mut()
                .focus_handles
                .insert(node.id.clone(), focus.clone());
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
            window_state(cx)
                .borrow_mut()
                .contexts
                .entry(node.id.clone())
                .or_default()
                .insert(provider.model, model);
            tracing::debug!(node = %node.id, model = provider.name, "context created");
        }
        let view = (component.create)(node, slots.clone(), window, cx);
        restore_view_state(node, &view, window, cx);
        let wrapped: AnyView = cx
            .new(|_| NodeView {
                node: node.id.clone(),
                focus,
                view,
                zone: None,
            })
            .into();

        let state_handle = window_state(cx);
        let layout_state = state_handle.borrow();
        layout_state
            .views
            .borrow_mut()
            .insert(node.id.clone(), wrapped.clone());
        wrapped
    });
    for (slot, nodes) in children {
        for child in &nodes {
            let _ = create_view(
                child,
                Some((&node.id, &node.component, &component.slots, &slot)),
                window,
                cx,
            );
        }
    }
    if created
        && let Some(axis) = match node.component.as_str() {
            "yard.row" => Some("row"),
            "yard.column" => Some("column"),
            _ => None,
        }
    {
        tracing::debug!(
            axis,
            children = slots.views("children").len(),
            "split created"
        );
    }
    if created && node.component.as_str() == "yard.tabs" {
        tracing::debug!(tabs = slots.views("children").len(), "tabs created");
    }
    Some(view)
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _window_scope = window_context(window, cx);
        tracing::trace!("rendering shell");
        let zoomed = try_window_state(cx).and_then(|state_handle| {
            let layout_state = state_handle.borrow();
            layout_state.laid_out.borrow_mut().clear();
            layout_state.zoomed.clone()
        });
        if let Some(node) = zoomed
            && empty_now(cx, &node, Emptiness::Layout)
        {
            cx.defer_in(window, move |_, window, cx| {
                let _window_scope = window_scope(window, cx);
                if try_window_state(cx).is_some_and(|state_handle| {
                    let layout_state = state_handle.borrow();
                    layout_state.zoomed.as_ref() == Some(&node)
                }) {
                    tracing::debug!(node = %node, "zoomed node is empty");
                    Extension::shell().zoom_out(cx);
                }
            });
        }
        cx.defer_in(window, |shell, window, cx| {
            pages::track_focus(window, cx);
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
            .when(side_bar_state(cx, SideBar::Left).is_some(), |root| {
                root.on_action(|_: &ToggleLeftSideBar, window, cx| {
                    side_bars::toggle(cx, window, SideBar::Left)
                })
            })
            .when(side_bar_state(cx, SideBar::Right).is_some(), |root| {
                root.on_action(|_: &ToggleRightSideBar, window, cx| {
                    side_bars::toggle(cx, window, SideBar::Right)
                })
            })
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
            .on_action(|_: &ToggleZoom, window, cx| {
                let _window_scope = window_scope(window, cx);
                layout_action(LayoutAction::ToggleZoom, None, window, cx);
            })
            .on_action(|_: &Hide, window, cx| {
                let _window_scope = window_scope(window, cx);
                layout_action(LayoutAction::Hide, None, window, cx);
            })
            .on_action(|_: &SelectNextPage, window, cx| pages::adjacent(window, cx, true))
            .on_action(|_: &SelectPreviousPage, window, cx| pages::adjacent(window, cx, false))
            .on_action(|_: &ClosePage, window, cx| pages::close_selected(window, cx))
            .on_action(|_: &SelectNextTab, window, cx| {
                let _window_scope = window_scope(window, cx);
                layout_action(LayoutAction::SelectNextTab, None, window, cx);
            })
            .on_action(|_: &FocusLeft, window, cx| {
                let _window_scope = window_scope(window, cx);
                layout_action(LayoutAction::FocusLeft, None, window, cx);
            })
            .on_action(|_: &FocusRight, window, cx| {
                let _window_scope = window_scope(window, cx);
                layout_action(LayoutAction::FocusRight, None, window, cx);
            })
            .on_action(|_: &FocusUp, window, cx| {
                let _window_scope = window_scope(window, cx);
                layout_action(LayoutAction::FocusUp, None, window, cx);
            })
            .on_action(|_: &FocusDown, window, cx| {
                let _window_scope = window_scope(window, cx);
                layout_action(LayoutAction::FocusDown, None, window, cx);
            })
            .on_action(|_: &SelectPreviousTab, window, cx| {
                let _window_scope = window_scope(window, cx);
                layout_action(LayoutAction::SelectPreviousTab, None, window, cx);
            })
            .relative()
            .size_full()
            .grid()
            .grid_cols(1)
            .grid_rows(1)
            .font(yard_ui::ui_font(cx))
            .text_color(yard_ui::palette(cx).text)
            .on_drop::<DraggedNode>(|dragged, window, cx| {
                let _window_scope = window_scope(window, cx);
                refresh_after_drop(cx);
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

/// Handles `yard::Quit` for the whole application.
pub fn handle_quit(cx: &mut App) {
    // TODO(close-guard-session-end): the Dock's Quit, logout, and shutdown end the application without running the close guards. Unblocked by a GPUI hook on each system (applicationShouldTerminate:, WM_QUERYENDSESSION, a session-end hook on Linux). See https://github.com/Riso-platform-factory/YARD/issues/17.
    // https://github.com/Riso-platform-factory/YARD/issues/17
    set_app_action_handler(cx, |_: &Quit, cx| {
        if let Some(hook) = cx.try_global::<CloseRequestHook>() {
            (hook.quit)(cx);
            return;
        }
        let _group = tracing::info_span!("app-quit", windows = cx.windows().len()).entered();
        tracing::debug!("quitting");
        // Action dispatch still holds the active window until it returns.
        cx.defer(|cx| {
            pages::close_all_windows(cx);
            cx.quit();
        });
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
    let menus: Rc<[OwnedMenu]> = menus.into_iter().map(Menu::owned).collect();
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
    menus: Rc<[OwnedMenu]>,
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

fn any_always_on_top_item(menu: &OwnedMenu, matches: impl Fn(bool) -> bool + Copy) -> bool {
    menu.items.iter().any(|item| match item {
        OwnedMenuItem::Submenu(menu) => any_always_on_top_item(menu, matches),
        OwnedMenuItem::Action {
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

pub(crate) fn application_menus(cx: &App) -> Rc<[OwnedMenu]> {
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

fn filter_menu(mut menu: OwnedMenu, show_always_on_top: bool, show_open_recent: bool) -> OwnedMenu {
    menu.items = menu
        .items
        .into_iter()
        .filter_map(|item| match item {
            OwnedMenuItem::Action { ref action, .. }
                if (!show_always_on_top && action.as_any().is::<ToggleAlwaysOnTop>())
                    || (!show_open_recent && action.as_any().is::<OpenRecent>()) =>
            {
                None
            }
            OwnedMenuItem::Submenu(menu) => Some(OwnedMenuItem::Submenu(filter_menu(
                menu,
                show_always_on_top,
                show_open_recent,
            ))),
            item => Some(item),
        })
        .collect();
    menu
}

fn gpui_menu(menu: OwnedMenu, state: AlwaysOnTopMenuState) -> Menu {
    fn label(name: SharedString) -> SharedString {
        #[cfg(target_os = "macos")]
        let name = yard_ui::MenuAccessKey::display_label(&name);
        name
    }
    Menu::new(label(menu.name))
        .disabled(menu.disabled)
        .items(menu.items.into_iter().filter_map(|item| {
            Some(match item {
                OwnedMenuItem::Action {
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
                        name: label(name.into()),
                        action,
                        os_action,
                        checked,
                        disabled,
                    }
                }
                OwnedMenuItem::Submenu(menu) => MenuItem::Submenu(gpui_menu(menu, state)),
                OwnedMenuItem::SystemMenu(menu) => {
                    MenuItem::os_submenu(label(menu.name), menu.menu_type)
                }
                OwnedMenuItem::Separator => MenuItem::Separator,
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
        let group = group.clone();
        // GPUI can cascade only after the source window leaves the update stack.
        cx.defer(move |cx| group.in_scope(|| open(cx)));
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
        let _ = active.update(cx, |_, window, cx| {
            let toast = yard_ui::Toast::localized(yard_ui::ToastKind::Error, |cx| {
                yard_i18n::t(cx, "yard_shell.window_open_failed")
            });
            Extension::shell().show_toast(toast, window, cx);
        });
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

/// Snapshot of the feedback nodes published by the live region.
#[doc(hidden)]
pub fn debug_feedback_a11y_snapshot(window: &Window, cx: &App) -> gpui::accesskit::TreeUpdate {
    let mut payload = yard_ui::debug_production_a11y_snapshot(window, cx);
    payload.nodes.retain(|(_, node)| node.live().is_some());
    payload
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
        let (host, window) = app.update(|cx| {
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
            let window = cx
                .open_window(gpui::WindowOptions::default(), |window, cx| {
                    if let Some(saved) = &saved {
                        new_session_shell(window, cx, &saved[0])
                    } else {
                        new_shell(window, cx)
                    }
                })
                .unwrap();
            (host, window)
        });
        settle_session(app);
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
                    false,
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
