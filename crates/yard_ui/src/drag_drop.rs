//! Drag between components, or accept file batches from the system.

mod component;

pub use component::{
    ComponentDragSource, ComponentDropTarget, ComponentDropped, ComponentPayload, DragPayload,
};

use crate::{ActionRow, Button, FileDialogError, Label, Space, color, v_flex};
use gpui::{
    A11ySubtreeBuilder, AnyView, App, Bounds, Context, Corners, Div, Edges, Element, ElementId,
    EntityId, EventEmitter, ExternalPaths, Global, GlobalElementId, Hitbox, HitboxId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, ParentElement,
    PathPromptOptions, Pixels, Render, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, WindowId,
    accesskit::{Action, Live, Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate},
    canvas, div, px, quad,
};
use std::{
    any::TypeId,
    borrow::Cow,
    cell::{Cell, OnceCell, RefCell},
    collections::{HashMap, VecDeque},
    fs::Metadata,
    future::{Future, poll_fn},
    io,
    path::{Path, PathBuf},
    pin::{Pin, pin},
    rc::{Rc, Weak},
    sync::Arc,
    task::Poll,
    time::Duration,
};
use tracing::{Instrument, Span};

const MAX_PATHS: usize = 256;
const VALIDATION_TIMEOUT: Duration = Duration::from_secs(5);

/// An accepted batch, in the original order and with the original path spelling.
pub struct FilesDropped {
    pub paths: Vec<PathBuf>,
}

type Reply = Box<dyn FnOnce(Result<Option<Vec<PathBuf>>, FileDialogError>, &mut App)>;
type Chooser = dyn Fn(PathPromptOptions, &mut App, Reply);
type MetadataFuture = Pin<Box<dyn Future<Output = io::Result<Metadata>> + Send>>;
type MetadataProbe = dyn Fn(PathBuf) -> MetadataFuture + Send + Sync;

/// A labelled target for external files, with an equivalent chooser button.
pub struct FileDropTarget {
    id: SharedString,
    label: SharedString,
    policy: Policy,
    content: Option<AnyView>,
    chooser: Rc<Chooser>,
    probe: Arc<MetadataProbe>,
    validation_timeout: Duration,
    mounts: HashMap<WindowId, Weak<Mount>>,
}

impl EventEmitter<FilesDropped> for FileDropTarget {}

impl FileDropTarget {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            policy: Policy::default(),
            content: None,
            chooser: Rc::new(|options, cx, reply| {
                let selection = cx.prompt_for_paths(options);
                cx.spawn(async move |cx| {
                    let paths = match selection.await {
                        Ok(Ok(paths)) => Ok(paths),
                        Ok(Err(error)) => {
                            let error = FileDialogError::classify(error.as_ref());
                            let (level, _) = error.diagnostic();
                            log::log!(level, "could not show file drop chooser");
                            Err(error)
                        }
                        Err(_) => Ok(None),
                    };
                    cx.update(|cx| reply(paths, cx));
                })
                .detach();
            }),
            #[allow(clippy::disallowed_methods, reason = "runs on the background executor")]
            probe: Arc::new(|path| Box::pin(async move { path.metadata() })),
            validation_timeout: VALIDATION_TIMEOUT,
            mounts: HashMap::new(),
        }
    }

    /// Restrict files to these case-insensitive suffixes. An empty list allows all files.
    pub fn with_suffixes(mut self, suffixes: impl IntoIterator<Item = &'static str>) -> Self {
        self.policy.suffixes = suffixes
            .into_iter()
            .map(|suffix| format!(".{}", suffix.trim_start_matches('.').to_lowercase()))
            .collect();
        self
    }

    /// Allow folders as well as files. Suffix restrictions apply only to files.
    pub fn with_folders(mut self, folders: bool) -> Self {
        self.policy.folders = folders;
        self
    }

    pub fn with_content(mut self, content: AnyView) -> Self {
        self.content = Some(content);
        self
    }

    /// Bind a chooser service such as the extension's `choose_paths`.
    pub fn with_chooser(
        mut self,
        chooser: impl Fn(PathPromptOptions, &mut App, Reply) + 'static,
    ) -> Self {
        self.chooser = Rc::new(chooser);
        self
    }

    #[doc(hidden)]
    pub fn with_metadata_probe(
        mut self,
        probe: impl Fn(PathBuf) -> MetadataFuture + Send + Sync + 'static,
    ) -> Self {
        self.probe = Arc::new(probe);
        self
    }

    #[doc(hidden)]
    pub fn with_validation_timeout(mut self, timeout: Duration) -> Self {
        self.validation_timeout = timeout;
        self
    }

    fn mounted(&self, mount: &MountRef) -> Option<Rc<Mount>> {
        let current = self.mounts.get(&mount.window)?;
        if !current.ptr_eq(&mount.state) {
            return None;
        }
        current.upgrade()
    }

    // yard_log sink filters withhold GPUI refused drop URLs.
    fn receive(&self, paths: Cow<'_, [PathBuf]>, mount: MountRef, cx: &mut Context<Self>) {
        let span = tracing::info_span!(
            "file-drop",
            files = paths.len() as u64,
            result = tracing::field::Empty,
        );
        if let Err(reason) = check_count(paths.len()) {
            span.in_scope(|| {
                let result = self.finish(Err(reason), &mount, cx);
                log_result(&span, result);
            });
            return;
        }

        let paths = paths.into_owned();
        let executor = cx.background_executor().clone();
        let timeout = self.validation_timeout;
        let started = executor.now();
        let timer = executor.timer(timeout);
        let policy = self.policy.clone();
        let probe = self.probe.clone();
        let validation = executor.spawn({
            let clock = executor.clone();
            async move {
                for path in &paths {
                    if clock.now().duration_since(started) >= timeout {
                        return Err(Refusal::Timeout);
                    }
                    let metadata = probe(path.clone())
                        .await
                        .map_err(|_| Refusal::Unavailable)?;
                    policy.check_kind(path, &metadata)?;
                }
                Ok(paths)
            }
            .instrument(span.clone())
        });
        let completion_span = span.clone();
        cx.spawn(async move |target, cx| {
            async move {
                let mut validation = pin!(validation);
                let mut timer = pin!(timer);
                let result = poll_fn(|cx| {
                    // The deadline wins if both became ready while the UI was busy.
                    if executor.now().duration_since(started) >= timeout
                        || timer.as_mut().poll(cx).is_ready()
                    {
                        Poll::Ready(Err(Refusal::Timeout))
                    } else {
                        validation.as_mut().poll(cx)
                    }
                })
                .await;
                let result = target
                    .update(cx, |target, cx| target.finish(result, &mount, cx))
                    .unwrap_or("ignored");
                log_result(&completion_span, result);
            }
            .instrument(span)
            .await
        })
        .detach();
    }

    fn finish(
        &self,
        result: Result<Vec<PathBuf>, Refusal>,
        mount: &MountRef,
        cx: &mut Context<Self>,
    ) -> &'static str {
        let Some(mount) = self.mounted(mount) else {
            return "ignored";
        };
        let (feedback, result) = match result {
            Ok(paths) => {
                cx.emit(FilesDropped { paths });
                (Feedback::Accepted, "ok")
            }
            Err(reason) => {
                tracing::info!(reason = reason.code(), "file drop refused");
                (Feedback::Refused(reason), "refused")
            }
        };
        mount.status.publish(feedback);
        cx.notify();
        result
    }

    #[doc(hidden)]
    pub fn debug_a11y_snapshot(&self, window: &Window, cx: &App) -> TreeUpdate {
        let mounted = self
            .mounts
            .get(&window.window_handle().window_id())
            .and_then(Weak::upgrade);
        let (revision, feedback) = mounted
            .as_deref()
            .map_or((0, Feedback::Idle), Mount::feedback);
        let (group_id, files_id, folder_id) = (NodeId(0), NodeId(1), NodeId(2));
        let status_id = NodeId(revision.wrapping_add(3));
        let mut group = Node::new(Role::Group);
        group.set_label(self.label.as_str());
        let mut nodes = vec![(files_id, Choice::Files.a11y_node(cx))];
        if self.policy.folders {
            nodes.push((folder_id, Choice::Folder.a11y_node(cx)));
        }
        let mut status = Node::new(Role::Status);
        write_status(&mut status, &feedback.message(cx));
        nodes.push((status_id, status));
        group.set_children(nodes.iter().map(|(id, _)| *id).collect::<Vec<_>>());
        nodes.push((group_id, group));
        TreeUpdate {
            nodes,
            tree: Some(TreeInfo::new(group_id)),
            tree_id: TreeId::ROOT,
            focus: group_id,
        }
    }

    fn chooser_button(
        &self,
        choice: Choice,
        mount: MountRef,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let chooser = self.chooser.clone();
        let target = cx.weak_entity();
        let selector = format!("{}/{}", self.id, choice.id());
        let button = Button::new(choice.id(), choice.label(cx)).on_click(move |_, cx| {
            let target = target.clone();
            let mount = mount.clone();
            chooser(
                choice.options(),
                cx,
                Box::new(move |result, cx| {
                    let Some(target) = target.upgrade() else {
                        return;
                    };
                    target.update(cx, |target, cx| {
                        let Some(state) = target.mounted(&mount) else {
                            return;
                        };
                        let feedback = match result {
                            Ok(Some(paths)) => {
                                return target.receive(Cow::Owned(paths), mount, cx);
                            }
                            Ok(None) => Feedback::Cancelled,
                            Err(error) => Feedback::DialogError(error),
                        };
                        state.status.publish(feedback);
                        cx.notify();
                    });
                }),
            );
        });
        div().debug_selector(move || selector).child(button)
    }
}

impl Render for FileDropTarget {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity_id = cx.entity_id();
        let mounted = window.use_keyed_state(("file-drop-mount", entity_id), cx, |_, _| {
            Rc::new(Mount::default())
        });
        let state = mounted.read(cx).clone();
        let mount = MountRef {
            window: window.window_handle().window_id(),
            state: Rc::downgrade(&state),
        };
        self.mounts.retain(|_, state| state.strong_count() != 0);
        self.mounts.insert(mount.window, mount.state.clone());
        let (revision, feedback) = state
            .status
            .next(window, cx, entity_id)
            .unwrap_or_else(|| state.feedback());
        let status = feedback.message(cx);
        let route = DropRouteSlot::default();
        let file_type = TypeId::of::<ExternalPaths>();
        let over = Rc::new(Cell::new(false));
        let policy = self.policy.clone();
        let buttons = ActionRow::new()
            .child(self.chooser_button(Choice::Files, mount.clone(), cx))
            .children(
                self.policy
                    .folders
                    .then(|| self.chooser_button(Choice::Folder, mount.clone(), cx)),
            );
        let border = color("border_variant", cx).unwrap_or_else(|| crate::palette(cx).border);

        let element = v_flex()
            .id(self.id.clone())
            .role(Role::Group)
            .aria_label(self.label.clone())
            .relative()
            .items_start()
            .p(Space::S8.rems(cx))
            .gap(Space::S4.rems(cx))
            .rounded_md()
            .border_1()
            .border_color(border)
            .drag_over::<ExternalPaths>({
                let over = over.clone();
                let state = state.clone();
                let route = route.clone();
                move |style, paths, window, cx| {
                    if !route.is_destination(file_type, window, cx) {
                        return style;
                    }
                    over.set(true);
                    let feedback = Some(policy.hover_feedback(paths.paths()));
                    if state.hover.replace(feedback) != feedback {
                        tracing::trace!("file drop hover entered");
                        cx.defer(move |cx| cx.notify(entity_id));
                    }
                    style.border_color(border.opacity(0.))
                }
            })
            .on_drop({
                let route = route.clone();
                cx.listener(move |target, paths: &ExternalPaths, window, cx| {
                    if route.is_destination(file_type, window, cx) {
                        target.receive(Cow::Borrowed(paths.paths()), mount.clone(), cx);
                    }
                })
            })
            // Paint the hover fill and outline together behind the target's content.
            .child(
                canvas(|_, _, _| (), {
                    let state = state.clone();
                    move |bounds, (), window, cx| {
                        if over.get() {
                            if let (Some(background), Some(border)) = (
                                color("drop_target_background", cx),
                                color("drop_target_border", cx),
                            ) {
                                let width = px(1.); // ui-rules: a 1 px drop target outline.
                                window.paint_quad(quad(
                                    bounds.dilate(width),
                                    Corners::all(Space::S6.px(window, cx)),
                                    background,
                                    Edges::all(width),
                                    border,
                                    Default::default(),
                                ));
                            }
                        } else if state.hover.take().is_some() {
                            tracing::trace!("file drop hover cleared");
                            cx.defer(move |cx| cx.notify(entity_id));
                        }
                    }
                })
                .absolute()
                .inset_0(),
            )
            .child(Label::new(self.label.clone()))
            .child(buttons)
            .child(polite_status(status, revision, window, cx))
            .children(self.content.iter().cloned());
        route.wrap(element, [file_type].into())
    }
}

// Use the same clipped hitbox and order as GPUI's typed release handlers.
#[derive(Clone, Default)]
struct DropRouteSlot(Rc<OnceCell<Rc<DropRoute>>>);

struct DropRoute {
    hitbox: OnceCell<HitboxId>,
    types: Rc<[TypeId]>,
}

#[derive(Default)]
struct DropRoutes(HashMap<WindowId, Vec<Weak<DropRoute>>>);

impl Global for DropRoutes {}

impl DropRouteSlot {
    fn wrap(self, element: Stateful<Div>, types: Rc<[TypeId]>) -> RoutedDrop {
        RoutedDrop {
            element,
            slot: self,
            types,
        }
    }

    fn is_destination(&self, kind: TypeId, window: &Window, cx: &App) -> bool {
        let Some(own) = self.0.get() else {
            return false;
        };
        cx.global::<DropRoutes>()
            .0
            .get(&window.window_handle().window_id())
            .and_then(|routes| {
                routes.iter().rev().filter_map(Weak::upgrade).find(|route| {
                    route.types.contains(&kind)
                        && route
                            .hitbox
                            .get()
                            .is_some_and(|hitbox| hitbox.is_hovered(window))
                })
            })
            .is_some_and(|winner| Rc::ptr_eq(own, &winner))
    }
}

struct RoutedDrop {
    element: Stateful<Div>,
    slot: DropRouteSlot,
    types: Rc<[TypeId]>,
}

impl Element for RoutedDrop {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.element)
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.element.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.element.request_layout(id, inspector, window, cx)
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
        let route = Rc::new(DropRoute {
            hitbox: OnceCell::new(),
            types: self.types.clone(),
        });
        let routes = &mut cx.default_global::<DropRoutes>().0;
        routes.retain(|_, routes| {
            routes.retain(|route| route.strong_count() != 0);
            !routes.is_empty()
        });
        routes
            .entry(window.window_handle().window_id())
            .or_default()
            .push(Rc::downgrade(&route));
        let hitbox = self
            .element
            .prepaint(id, inspector, bounds, layout, window, cx);
        if let Some(hitbox) = &hitbox {
            // Fails only when a value is already set; the first value stays active.
            route.hitbox.set(hitbox.id).ok();
            // Fails only when a value is already set; the first value stays active.
            self.slot.0.set(route).ok();
        }
        hitbox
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
        self.element
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
    }

    fn a11y_role(&self) -> Option<Role> {
        self.element.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut Node) {
        self.element.write_a11y_info(node);
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        Element::a11y_synthetic_children(&mut self.element, prepaint, builder);
    }
}

#[derive(Default)]
struct DropStatus<T> {
    latest: RefCell<(u64, T)>,
    pending: RefCell<VecDeque<(u64, T)>>,
}

impl<T: Clone> DropStatus<T> {
    fn publish(&self, value: T) {
        let mut latest = self.latest.borrow_mut();
        let revision = latest.0.wrapping_add(1);
        self.pending
            .borrow_mut()
            .push_back((revision, value.clone()));
        *latest = (revision, value);
    }

    fn latest(&self) -> (u64, T) {
        self.latest.borrow().clone()
    }

    fn next(&self, window: &Window, cx: &mut App, entity: EntityId) -> Option<(u64, T)> {
        // Validation can finish more than once between draws. Put each result in its own
        // accessibility update so the platform can announce it even when the text repeats.
        let mut pending = self.pending.borrow_mut();
        let result = pending.pop_front();
        if !pending.is_empty() {
            window.defer(cx, move |_, cx| cx.notify(entity));
        }
        result
    }
}

fn polite_status(
    text: SharedString,
    revision: u64,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let label = text.clone();
    div()
        .id(("status", revision))
        .role(Role::Status)
        .a11y_synthetic_children(move |builder| write_status(builder.parent_node(), &label))
        .child(crate::text::TextAccessibility {
            element: Label::caption(text.clone())
                .render(window, cx)
                .into_element(),
            text,
            id: "status-text".into(),
            role: Role::Label,
        })
}

fn log_result(span: &Span, result: &str) {
    span.record("result", result);
    tracing::debug!(result, "file drop complete");
}

fn write_status(node: &mut Node, text: &SharedString) {
    node.set_label(text.as_str());
    node.set_value(text.as_str());
    node.set_live(Live::Polite);
    node.set_live_atomic();
}

#[derive(Clone, Default)]
struct Policy {
    folders: bool,
    suffixes: Vec<String>,
}

impl Policy {
    fn hover_feedback(&self, paths: &[PathBuf]) -> Feedback {
        if let Err(reason) = check_count(paths.len()) {
            return Feedback::Refused(reason);
        }
        // An unmatched suffix could belong to a folder when folders are enabled.
        if !self.folders && paths.iter().any(|path| !self.matches_suffix(path)) {
            return Feedback::Refused(Refusal::Suffix);
        }
        Feedback::Release
    }

    fn check_kind(&self, path: &Path, metadata: &Metadata) -> Result<(), Refusal> {
        if metadata.is_dir() {
            return self.folders.then_some(()).ok_or(Refusal::Folder);
        }
        if !metadata.is_file() {
            return Err(Refusal::Unavailable);
        }
        self.matches_suffix(path)
            .then_some(())
            .ok_or(Refusal::Suffix)
    }

    fn matches_suffix(&self, path: &Path) -> bool {
        if self.suffixes.is_empty() {
            return true;
        }
        let Some(name) = path.file_name() else {
            return false;
        };
        let bytes = name.as_encoded_bytes();
        // A suffix starting at an ASCII dot can be UTF-8 even when its basename isn't.
        bytes.iter().enumerate().any(|(index, byte)| {
            *byte == b'.'
                && std::str::from_utf8(&bytes[index..]).is_ok_and(|suffix| {
                    let suffix = suffix.to_lowercase();
                    self.suffixes.contains(&suffix)
                })
        })
    }
}

fn check_count(count: usize) -> Result<(), Refusal> {
    match count {
        0 => Err(Refusal::Empty),
        1..=MAX_PATHS => Ok(()),
        _ => Err(Refusal::TooMany),
    }
}

#[derive(Clone, Copy)]
enum Choice {
    Files,
    Folder,
}

impl Choice {
    fn id(self) -> &'static str {
        match self {
            Self::Files => "choose-files",
            Self::Folder => "choose-folder",
        }
    }

    fn label(self, cx: &App) -> SharedString {
        let key = match self {
            Self::Files => "yard_ui.file_drop_choose",
            Self::Folder => "yard_ui.file_drop_choose_folder",
        };
        yard_i18n::t(cx, key)
    }

    fn options(self) -> PathPromptOptions {
        let files = matches!(self, Self::Files);
        PathPromptOptions {
            files,
            directories: !files,
            multiple: files,
            prompt: None,
        }
    }

    fn a11y_node(self, cx: &App) -> Node {
        let mut button = Node::new(Role::Button);
        button.set_label(self.label(cx).as_str());
        button.add_action(Action::Click);
        button
    }
}

#[derive(Default)]
struct Mount {
    hover: Cell<Option<Feedback>>,
    status: DropStatus<Feedback>,
}

impl Mount {
    fn feedback(&self) -> (u64, Feedback) {
        let (revision, status) = self.status.latest();
        (revision, self.hover.get().unwrap_or(status))
    }
}

#[derive(Clone)]
struct MountRef {
    window: WindowId,
    state: Weak<Mount>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Feedback {
    #[default]
    Idle,
    Release,
    Accepted,
    Cancelled,
    DialogError(FileDialogError),
    Refused(Refusal),
}

impl Feedback {
    fn message(self, cx: &App) -> SharedString {
        let key = match self {
            Self::Idle => "yard_ui.file_drop_idle",
            Self::Release => "yard_ui.file_drop_release",
            Self::Accepted => "yard_ui.file_drop_accepted",
            Self::Cancelled => "yard_ui.file_drop_cancelled",
            Self::DialogError(error) => return error.message(cx),
            Self::Refused(Refusal::Empty) => "yard_ui.file_drop_empty",
            Self::Refused(Refusal::Folder) => "yard_ui.file_drop_folder",
            Self::Refused(Refusal::Suffix) => "yard_ui.file_drop_suffix",
            Self::Refused(Refusal::Unavailable) => "yard_ui.file_drop_unavailable",
            Self::Refused(Refusal::TooMany) => "yard_ui.file_drop_too_many",
            Self::Refused(Refusal::Timeout) => "yard_ui.file_drop_timeout",
        };
        yard_i18n::t(cx, key)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Refusal {
    Empty,
    Folder,
    Suffix,
    Unavailable,
    TooMany,
    Timeout,
}

impl Refusal {
    fn code(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Folder => "folder",
            Self::Suffix => "unsupported-suffix",
            Self::Unavailable => "unavailable",
            Self::TooMany => "too-many-files",
            Self::Timeout => "timeout",
        }
    }
}
