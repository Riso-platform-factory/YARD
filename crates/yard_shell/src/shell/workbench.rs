use super::*;

mod arrangement;
pub(super) use arrangement::{ArrangedFrame, ArrangementBounds, custom_arrangement};
pub use arrangement::{Arrangement, BarSpan, Span};

gpui::actions!(
    yard,
    [
        ToggleActivityBar,
        TogglePrimarySideBar,
        ToggleSecondarySideBar,
        TogglePanel,
        FocusActivityBar,
        FocusPrimarySideBar,
        FocusEditorArea,
        FocusPanel,
        FocusSecondarySideBar,
        FocusNextPart,
        FocusPreviousPart
    ]
);

pub(super) const FRAME: &str = "yard-workbench";
pub(super) const ACTIVITY: &str = "yard-activity-bar";
pub(super) const PRIMARY: &str = "yard-primary-side-bar";
pub(super) const CENTER: &str = "yard-workbench-center";
pub(super) const EDITOR: &str = "yard-editor-area";
pub(super) const PANEL: &str = "yard-panel";
pub(super) const SECONDARY: &str = "yard-secondary-side-bar";

const FOCUS_ORDER: [&str; 7] = [
    "title_bar",
    ACTIVITY,
    PRIMARY,
    EDITOR,
    PANEL,
    SECONDARY,
    "status_bar",
];

pub(super) fn is_chrome_bar(node: &NodeId) -> bool {
    matches!(node.as_str(), "title_bar" | "status_bar")
}

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = yard, no_json, no_register)]
pub(super) struct TitleFocusScope;

#[derive(Clone, Debug, PartialEq, gpui::Action)]
#[action(namespace = yard, no_json, no_register)]
pub(super) struct StatusFocusScope;

fn in_bar(part: &str, target: &FocusHandle, window: &Window) -> bool {
    match part {
        "title_bar" => window.is_action_available_in(&TitleFocusScope, target),
        "status_bar" => window.is_action_available_in(&StatusFocusScope, target),
        _ => false,
    }
}

pub(super) fn region(node: &NodeId) -> Option<(Role, &'static str)> {
    Some(match node.as_str() {
        ACTIVITY => (Role::Toolbar, "yard_shell.workbench.activity_bar"),
        PRIMARY => (Role::Group, "yard_shell.workbench.primary_side_bar"),
        EDITOR => (Role::Main, "yard_shell.workbench.editor"),
        PANEL => (Role::Group, "yard_shell.workbench.panel"),
        SECONDARY => (Role::Group, "yard_shell.workbench.secondary_side_bar"),
        _ => return None,
    })
}

/// Finds the workbench part that owns a node, including a zoomed descendant.
pub(super) fn part_of(state: &WindowState, node: &NodeId) -> Option<NodeId> {
    state.workbench?;
    let layers = state.tree.borrow();
    let tree = layers.current();
    let mut current = node.clone();
    while !is_anchor(&current) {
        current = current_location(tree, &current)?.0;
    }
    Some(current)
}

pub(super) fn remember_focus(state: &mut WindowState, node: &NodeId) {
    if let Some(part) = part_of(state, node)
        && &part != node
    {
        state.workbench_focus.insert(part, node.clone());
    }
}

fn focus_part(part: &str, window: &mut Window, cx: &mut App) {
    if has_modal(window, cx) {
        return;
    }
    let _group = tracing::info_span!("workbench-focus", part).entered();
    let state_handle = window_state(cx);
    let part_id = NodeId::parse(part).unwrap();
    if anchor_is_empty(&state_handle.borrow(), &part_id, Emptiness::Ask, cx) {
        tracing::info!(reason = "the anchor is empty", "focus refused");
        return;
    }
    if let Some(node) = focused_node(window, cx) {
        remember_focus(&mut state_handle.borrow_mut(), &node);
    }

    let shell = Extension::shell();
    if is_hidden(cx, part) {
        shell.set_hidden(cx, part, false);
        if is_hidden(cx, part) {
            return;
        }
        tracing::debug!("part shown for focus");
    }
    let previous = {
        let state = state_handle.borrow();
        state
            .workbench_focus
            .get(&part_id)
            .filter(|node| part_of(&state, node).as_ref() == Some(&part_id))
            .cloned()
    };
    let previous_focus = |cx: &App| {
        let node = previous.as_ref()?;
        node_focus_handle(cx, node.as_str()).map(|handle| (node.clone(), handle))
    };
    let mut target = previous_focus(cx);
    if target.is_none() {
        if zoomed(cx).is_some_and(|node| node != part) {
            shell.zoom_out(cx);
        }
        target = previous
            .and_then(|node| {
                reveal_remembered_node(&node, &part_id, cx).map(|handle| (node, handle))
            })
            .or_else(|| {
                state_handle
                    .borrow()
                    .focus_handles
                    .get(&part_id)
                    .map(|focus| (part_id, focus.handle.clone()))
            });
    }
    if let Some((node, handle)) = target {
        handle.focus(window, cx);
        tracing::debug!(%node, "part focused");
    }
}

/// Restores the tab selections along a visible descendant's path to its part.
fn reveal_remembered_node(node: &NodeId, part: &NodeId, cx: &mut App) -> Option<FocusHandle> {
    let (handle, tab_path) = {
        let state_handle = window_state(cx);
        let state = state_handle.borrow();
        let registry = cx.global::<Registry>();
        let layers = state.tree.borrow();
        let tree = layers.current();
        let views = state.views.borrow();
        let items = state.item_children.borrow();
        let handle = state.focus_handles.get(node)?.handle.clone();
        let mut child = node.clone();
        let mut tab_path = Vec::new();
        while &child != part {
            if hidden(tree, &child)
                || !views.contains_key(&child)
                || node_emptiness(registry, &state, tree, &views, &child, Emptiness::Ask, cx).0
            {
                return None;
            }
            let (parent, slot, _, _) = current_location(tree, &child)?;
            if !slot_nodes(tree, &items, &parent, slot.as_str()).contains(&child) {
                return None;
            }
            if component_of(tree, &parent).is_some_and(|kind| kind.as_str() == "yard.tabs") {
                let tabs = state
                    .tabs
                    .iter()
                    .filter_map(WeakEntity::upgrade)
                    .find(|tabs| tabs.read(cx).node == parent)?;
                tab_path.push((tabs, child));
            }
            child = parent;
        }
        (handle, tab_path)
    };
    for (tabs, child) in tab_path.into_iter().rev() {
        tabs.update(cx, |tabs, cx| {
            tabs.reselect = false;
            tabs.select(child, cx);
        });
    }
    Some(handle)
}

fn cycle_parts(forward: bool, window: &mut Window, cx: &mut App) {
    if has_modal(window, cx) {
        return;
    }
    let state_handle = window_state(cx);
    let current_focus = window.focused(cx);
    let bar_focus = |part: &str| {
        let node = NodeId::parse(part).unwrap();
        is_chrome_bar(&node)
            .then(|| {
                state_handle
                    .borrow()
                    .focus_handles
                    .get(&node)
                    .map(|focus| focus.handle.clone())
            })
            .flatten()
    };
    let current = focused_node(window, cx);
    let state = state_handle.borrow();
    let current_part = current.and_then(|node| part_of(&state, &node)).or_else(|| {
        ["title_bar", "status_bar"]
            .into_iter()
            .find(|part| {
                current_focus
                    .as_ref()
                    .is_some_and(|target| in_bar(part, target, window))
            })
            .and_then(|part| NodeId::parse(part).ok())
    });
    drop(state);
    let index =
        current_part.and_then(|part| FOCUS_ORDER.iter().position(|name| *name == part.as_str()));
    let len = FOCUS_ORDER.len();
    let start = index.unwrap_or(if forward { len - 1 } else { 0 });
    let count = if index.is_some() { len - 1 } else { len };
    for step in 1..=count {
        let index = if forward {
            start + step
        } else {
            start + len - step
        };
        let part = FOCUS_ORDER[index % len];
        let node = NodeId::parse(part).unwrap();
        if is_chrome_bar(&node) {
            let Some(bar) = bar_focus(part) else { continue };
            let _group = tracing::info_span!("workbench-focus", part).entered();
            // The bar marks the start of its tab group. Use GPUI's drawn tab
            // order so a control can own its focus handle inside any contribution.
            bar.focus(window, cx);
            window.focus_next(cx);
            if window
                .focused(cx)
                .is_some_and(|target| target != bar && in_bar(part, &target, window))
            {
                tracing::debug!("part focused");
                return;
            }
            tracing::info!(reason = "the bar has no tab stop", "focus refused");
            if let Some(previous) = &current_focus {
                previous.focus(window, cx);
            } else {
                window.blur(cx);
            }
        } else if !is_hidden(cx, part)
            && !anchor_is_empty(&state_handle.borrow(), &node, Emptiness::Ask, cx)
        {
            focus_part(part, window, cx);
            return;
        }
    }
}

pub(super) fn is_snap_preview(state: &WindowState, node: &NodeId, cx: &App) -> bool {
    let Some(part) = part_of(state, node) else {
        return false;
    };
    state
        .splits
        .iter()
        .filter_map(WeakEntity::upgrade)
        .any(|split| {
            let split = split.read(cx);
            split.workbench_visibility.is_some()
                && split
                    .shown_nodes
                    .iter()
                    .zip(split.shown_shares.borrow().iter())
                    .any(|(node, child)| node == &part && child.collapsed)
        })
}

pub(super) fn focused_node_for_hide(window: &Window, cx: &App) -> Option<NodeId> {
    focused_node(window, cx).or_else(|| {
        let state = window_state(cx);
        let state = state.borrow();
        let (handle, node) = state.workbench_preview_focus.as_ref()?;
        handle.is_focused(window).then(|| node.clone())
    })
}

/// Called after the visibility change, while the old focus path is still mounted.
pub(super) fn restore_focus_after_hide(
    part: &NodeId,
    focused: Option<NodeId>,
    window: &mut Window,
    cx: &mut App,
) {
    let state_handle = window_state(cx);
    let mut state = state_handle.borrow_mut();
    if let Some(node) = focused.filter(|node| part_of(&state, node).as_ref() == Some(part)) {
        remember_focus(&mut state, &node);
    } else if !std::iter::once(part)
        .chain(
            state
                .workbench_focus
                .get(part)
                .filter(|node| part_of(&state, node).as_ref() == Some(part)),
        )
        .any(|node| {
            state
                .focus_handles
                .get(node)
                .is_some_and(|focus| focus.handle.contains_focused(window, cx))
        })
    {
        return;
    }
    drop(state);
    focus_after_hide(part, window, cx);
}

pub(super) fn focus_after_hide(part: &NodeId, window: &mut Window, cx: &mut App) {
    let state_handle = window_state(cx);
    let state = state_handle.borrow();
    let _group = tracing::info_span!("workbench-focus", part = part.as_str()).entered();
    let editor = NodeId::parse(EDITOR).unwrap();
    let editor_focus = || {
        state
            .focus_handles
            .get(&editor)
            .map(|focus| focus.handle.clone())
    };
    let target = (!anchor_is_empty(&state, &editor, Emptiness::Remembered, cx))
        .then(editor_focus)
        .flatten()
        .or_else(|| state.root_focus_handle.clone());
    drop(state);
    if let Some(handle) = target {
        handle.focus(window, cx);
        tracing::debug!("focus fell back from the hidden part");
    }
}

const NODES: &[(&str, &str, &str, bool)] = &[
    (FRAME, "yard.row", "body", true),
    (ACTIVITY, "yard.activity_bar", FRAME, true),
    (PRIMARY, "yard.tabs", FRAME, true),
    (CENTER, "yard.column", FRAME, true),
    (EDITOR, "yard.editor_area", CENTER, true),
    (PANEL, "yard.tabs", CENTER, false),
    (SECONDARY, "yard.tabs", FRAME, false),
];

pub(super) fn contains(node: &NodeId) -> bool {
    NODES.iter().any(|(id, ..)| node.as_str() == *id)
}

/// A refused add shadows the real frame ID across a window's layout restore.
#[derive(Default)]
pub(super) struct ReplayCollisions(BTreeSet<NodeId>);

impl ReplayCollisions {
    pub(super) fn refuses(&mut self, operation: &Operation, op: &str, node: &NodeId) -> bool {
        if matches!(operation, Operation::Add { .. }) && contains(node) {
            self.0.insert(node.clone());
            warn_collision(op, node, "the workbench node ID is reserved");
            return true;
        }
        let collision = if self.0.contains(node) {
            Some(node)
        } else if let Operation::Add { parent, at, .. } | Operation::Move { parent, at, .. } =
            operation
        {
            if self.0.contains(parent) {
                Some(parent)
            } else if let Position::Before(anchor) | Position::After(anchor) = at {
                self.0.get(anchor)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(collision) = collision {
            warn_collision(
                op,
                node,
                &format!("refers to refused workbench add {collision}"),
            );
        }
        collision.is_some()
    }
}

fn warn_collision(op: &str, node: &NodeId, reason: &str) {
    tracing::info!(op, node = %node, reason, "skipped");
    log::warn!("skipped layout {op} on {node}: {reason}");
}

pub(super) fn visibility(tree: &Tree) -> [bool; 4] {
    [ACTIVITY, PRIMARY, PANEL, SECONDARY].map(|part| !tree.is_hidden(&NodeId::parse(part).unwrap()))
}

pub(super) fn is_split(node: &NodeId) -> bool {
    matches!(node.as_str(), FRAME | CENTER)
}

pub(super) fn owns_slot(parent: &NodeId) -> bool {
    is_split(parent) || parent.as_str() == EDITOR
}

pub(super) fn toggleable(node: &NodeId) -> bool {
    matches!(node.as_str(), ACTIVITY | PRIMARY | SECONDARY | PANEL)
}

pub(super) fn is_anchor(node: &NodeId) -> bool {
    toggleable(node) || node.as_str() == EDITOR
}

pub(super) fn anchor_is_empty(
    state: &WindowState,
    node: &NodeId,
    mode: Emptiness<'_>,
    cx: &App,
) -> bool {
    if state.workbench.is_none() || !is_anchor(node) {
        return false;
    }
    if node.as_str() == ACTIVITY {
        return true;
    }
    let layers = state.tree.borrow();
    let tree = layers.current();
    let views = state.views.borrow();
    if node.as_str() == EDITOR {
        // The editor still lays out its background when there is no root view.
        return state.extension_root.as_ref().is_none_or(|root| {
            !is_shown(tree, root) || (state.views_created && !views.contains_key(root))
        });
    }
    if !state.views_created {
        // Extensions may request a starting zoom before any views exist.
        return slot_nodes(tree, &state.item_children.borrow(), node, "children")
            .iter()
            .all(|child| hidden(tree, child));
    }
    node_emptiness(cx.global::<Registry>(), state, tree, &views, node, mode, cx).0
}

pub(super) fn sash_size(node: &NodeId) -> Option<Rems> {
    match node.as_str() {
        PRIMARY | SECONDARY => Some(Rems(16.)),
        PANEL => Some(Rems(12.)),
        _ => None,
    }
}

pub(super) fn minimum(node: &NodeId) -> Option<Size<Rems>> {
    match node.as_str() {
        ACTIVITY => Some(gpui::size(Rems(3.), Rems(0.))),
        PRIMARY | SECONDARY => Some(gpui::size(Rems(10.), Rems(0.))),
        CENTER | EDITOR => Some(DEFAULT_MINIMUM),
        PANEL => Some(gpui::size(Rems(0.), Rems(6.))),
        _ => None,
    }
}

fn place(tree: &mut Tree) {
    for &(part, component, parent, shown) in NODES {
        {
            let _place = tracing::info_span!(
                "node-place",
                node = part,
                component,
                parent,
                slot = "children"
            )
            .entered();
            let id = NodeId::parse(part).unwrap();
            tree.place(
                Node {
                    id: id.clone(),
                    component: ComponentId::parse(component).unwrap(),
                    extension: "yard".into(),
                    props: Props::new(),
                },
                &NodeId::parse(parent).unwrap(),
                SlotName::parse("children").unwrap(),
            )
            .expect("workbench node has a distinct id and a placed parent");
            if !shown {
                tree.set_hidden(&id, true)
                    .expect("workbench node is placed");
            }
        }
        tracing::debug!(part, shown, "placed in the startup layout");
    }
}

pub(super) fn components(components: &mut BTreeMap<ComponentId, Component>) {
    for (name, slots) in [
        ("yard.activity_bar", vec![]),
        (
            "yard.editor_area",
            vec![SlotName::parse("children").unwrap()],
        ),
    ] {
        components.insert(
            ComponentId::parse(name).unwrap(),
            Component {
                slots,
                create: Rc::new(|node, slots, _, cx| {
                    cx.new(|_| WorkbenchSurface {
                        node: node.id.clone(),
                        slots,
                    })
                    .into()
                }),
            },
        );
    }
}

struct WorkbenchSurface {
    node: NodeId,
    slots: Slots,
}

impl Render for WorkbenchSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _scope = window_context(window, cx);
        surface(
            &self.node,
            div().size_full().grid().grid_cols(1).grid_rows(1),
            cx,
        )
        .children(self.slots.views("children"))
    }
}

fn surface_background(color: &str, fallback: &str, cx: &App) -> gpui::Hsla {
    yard_ui::color(color, cx)
        .or_else(|| yard_ui::color(fallback, cx))
        .unwrap_or_else(|| yard_ui::palette(cx).background)
}

fn surface_border(color: &str, cx: &App) -> gpui::Hsla {
    yard_ui::color(color, cx).unwrap_or_else(|| yard_ui::palette(cx).border)
}

fn side_bar_surface(cx: &App) -> (gpui::Hsla, gpui::Hsla) {
    (
        surface_background("yard.side-bar-background", "panel_background", cx),
        surface_border("yard.side-bar-border", cx),
    )
}

pub(super) fn title_strip(width: Pixels, left: bool, cx: &App) -> Div {
    // TODO(sidebar-views): the left strip uses the side bar's background across the Activity Bar too.
    // Paint the Activity Bar's own background above it once #45 lets the Activity Bar hold contributions.
    let (background, border) = side_bar_surface(cx);
    let id = if left {
        "left-title-strip"
    } else {
        "right-title-strip"
    };
    div()
        .absolute()
        .top_0()
        .w(width)
        .h_full()
        .map(|strip| {
            if left {
                strip.left(-width)
            } else {
                strip.right(-width)
            }
        })
        .child(
            yard_ui::TitleBar::new(id)
                .flank_strip(left)
                .flank_surface(background, border),
        )
}

pub(super) fn surface(node: &NodeId, element: Div, cx: &App) -> Div {
    match node.as_str() {
        PRIMARY | SECONDARY => {
            let (background, border) = side_bar_surface(cx);
            let element = element.bg(background).border_color(border);
            if node.as_str() == PRIMARY {
                element.border_r_1()
            } else {
                element.border_l_1()
            }
        }
        PANEL => element
            .bg(surface_background(
                "yard.panel-background",
                "panel_background",
                cx,
            ))
            .border_color(surface_border("yard.panel-border", cx))
            .border_t_1(),
        EDITOR => element.bg(yard_ui::color("editor_background", cx)
            .unwrap_or_else(|| yard_ui::palette(cx).background)),
        _ => element,
    }
}

/// Installs the workbench in the startup layout before extensions place nodes.
pub fn enable_workbench(cx: &mut App) {
    enable_workbench_with(cx, Arrangement::default());
}

/// Installs the workbench with developer-selected spans.
pub fn enable_workbench_with(cx: &mut App, arrangement: Arrangement) {
    let registry = cx.default_global::<Registry>();
    let mut default = registry.default.borrow_mut();
    if default.workbench.is_some() {
        return;
    }
    let mut tree = default.tree.borrow_mut();
    let Some(startup) = tree.current_mut() else {
        return;
    };
    let applied = {
        let _group = tracing::info_span!("workbench-place", arrangement = ?arrangement).entered();
        let applied = if let Some(reason) = arrangement.refusal() {
            tracing::error!(reason, "workbench arrangement refused");
            log::error!("workbench arrangement refused: {reason}");
            Arrangement::default()
        } else {
            arrangement
        };
        place(startup);
        applied
    };
    drop(tree);
    default.workbench = Some(applied);
    drop(default);
    components(&mut registry.components);

    yard_ui::register_workbench_colors(cx);
    let shell = Extension::shell();
    shell.on_action(cx, |_: &ToggleActivityBar, window, cx| {
        toggle(ACTIVITY, window, cx)
    });
    shell.on_action(cx, |_: &TogglePrimarySideBar, window, cx| {
        toggle(PRIMARY, window, cx)
    });
    shell.on_action(cx, |_: &ToggleSecondarySideBar, window, cx| {
        toggle(SECONDARY, window, cx)
    });
    shell.on_action(cx, |_: &TogglePanel, window, cx| toggle(PANEL, window, cx));
    shell.on_action(cx, |_: &FocusActivityBar, window, cx| {
        focus_part(ACTIVITY, window, cx)
    });
    shell.on_action(cx, |_: &FocusPrimarySideBar, window, cx| {
        focus_part(PRIMARY, window, cx)
    });
    shell.on_action(cx, |_: &FocusEditorArea, window, cx| {
        focus_part(EDITOR, window, cx)
    });
    shell.on_action(cx, |_: &FocusPanel, window, cx| {
        focus_part(PANEL, window, cx)
    });
    shell.on_action(cx, |_: &FocusSecondarySideBar, window, cx| {
        focus_part(SECONDARY, window, cx)
    });
    shell.on_action(cx, |_: &FocusNextPart, window, cx| {
        cycle_parts(true, window, cx)
    });
    shell.on_action(cx, |_: &FocusPreviousPart, window, cx| {
        cycle_parts(false, window, cx)
    });
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    shell.bind_keys(
        cx,
        &[
            ("f6", Box::new(FocusNextPart), "Shell"),
            ("shift-f6", Box::new(FocusPreviousPart), "Shell"),
            (
                &format!("{modifier}-b"),
                Box::new(TogglePrimarySideBar),
                "Shell",
            ),
            (
                &format!("{modifier}-alt-b"),
                Box::new(ToggleSecondarySideBar),
                "Shell",
            ),
            (&format!("{modifier}-j"), Box::new(TogglePanel), "Shell"),
        ],
    );
}

fn toggle(part: &str, window: &mut Window, cx: &mut App) {
    let shown = is_hidden(cx, part);
    let _group = tracing::info_span!("workbench-toggle", part, shown).entered();
    if empty_now(cx, &NodeId::parse(part).unwrap(), Emptiness::Remembered) {
        tracing::info!("the anchor is empty");
    }
    set_hidden("yard", Some(window), cx, part, !shown);
    tracing::debug!(shown = !is_hidden(cx, part), "visibility updated");
}

pub(super) fn record_resize(
    split: &NodeId,
    nodes: &[NodeId],
    preferred: &[Option<Pixels>],
    resized: yard_ui::Resized,
    window: &mut Window,
    cx: &mut App,
) {
    let yard_ui::Resized::Dragged {
        sizes,
        snapped_shut,
        ..
    } = resized
    else {
        return;
    };
    for (index, ((part, size), preferred)) in nodes.iter().zip(sizes).zip(preferred).enumerate() {
        if snapped_shut.contains(&index) {
            set_hidden("yard", Some(window), cx, part.as_str(), true);
            continue;
        }
        if let yard_ui::AxisSize::Fixed(size) = size
            && sash_size(part).is_some()
            && Some(size) != *preferred
        {
            record_size(
                split,
                part,
                Some(Rems(f32::from(size) / f32::from(window.rem_size()))),
                cx,
            );
        }
    }
}

pub(super) fn record_size(split: &NodeId, part: &NodeId, size: Option<Rems>, cx: &mut App) {
    let mut sizes = {
        let tree = window_state(cx).borrow().tree.clone();
        let layers = tree.borrow();
        node_of(layers.current(), split)
            .and_then(|node| node.props.get("sizes"))
            .and_then(serde_json::Value::as_object)
            .cloned()
            .unwrap_or_default()
    };
    let previous = sizes.clone();
    if let Some(size) = size {
        sizes.insert(part.to_string(), serde_json::json!(size.0));
    } else {
        sizes.remove(part.as_str());
    }
    if sizes != previous {
        run_op("yard", None, cx, "props", split.as_str(), |_, node| {
            Ok(Operation::SetProps {
                node,
                props: encode_props(serde_json::json!({ "sizes": sizes }))?,
            })
        });
    }
}
