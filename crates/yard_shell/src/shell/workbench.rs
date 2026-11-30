use super::*;

gpui::actions!(
    yard,
    [
        ToggleActivityBar,
        TogglePrimarySideBar,
        ToggleSecondarySideBar,
        TogglePanel
    ]
);

pub(super) const FRAME: &str = "yard-workbench";
pub(super) const ACTIVITY: &str = "yard-activity-bar";
pub(super) const PRIMARY: &str = "yard-primary-side-bar";
pub(super) const CENTER: &str = "yard-workbench-center";
pub(super) const EDITOR: &str = "yard-editor-area";
pub(super) const PANEL: &str = "yard-panel";
pub(super) const SECONDARY: &str = "yard-secondary-side-bar";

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
    if !state.workbench || !is_anchor(node) {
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
    let _group = tracing::info_span!("workbench-place").entered();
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

pub(super) fn surface(node: &NodeId, element: Div, cx: &App) -> Div {
    let (background, border) = match node.as_str() {
        PRIMARY | SECONDARY => ("yard.side-bar-background", "yard.side-bar-border"),
        PANEL => ("yard.panel-background", "yard.panel-border"),
        EDITOR => ("editor_background", ""),
        _ => return element,
    };
    let element = element.bg(yard_ui::color(background, cx).unwrap_or_else(|| {
        let fallback = match node.as_str() {
            EDITOR => "editor_background",
            _ => "panel_background",
        };
        yard_ui::color(fallback, cx).unwrap_or_else(|| yard_ui::palette(cx).background)
    }));
    if border.is_empty() {
        return element;
    }
    let element = element
        .border_color(yard_ui::color(border, cx).unwrap_or_else(|| yard_ui::palette(cx).border));
    match node.as_str() {
        SECONDARY => element.border_l_1(),
        PANEL => element.border_t_1(),
        _ => element.border_r_1(),
    }
}

/// Installs the workbench in the startup layout before extensions place nodes.
pub fn enable_workbench(cx: &mut App) {
    let registry = cx.default_global::<Registry>();
    let mut default = registry.default.borrow_mut();
    if default.workbench {
        return;
    }
    let mut tree = default.tree.borrow_mut();
    let Some(startup) = tree.current_mut() else {
        return;
    };
    place(startup);
    drop(tree);
    default.workbench = true;
    drop(default);
    components(&mut registry.components);

    yard_ui::register_workbench_colors(cx);
    let shell = Extension::shell();
    shell.on_action(cx, |_: &ToggleActivityBar, _, cx| toggle(ACTIVITY, cx));
    shell.on_action(cx, |_: &TogglePrimarySideBar, _, cx| toggle(PRIMARY, cx));
    shell.on_action(cx, |_: &ToggleSecondarySideBar, _, cx| {
        toggle(SECONDARY, cx)
    });
    shell.on_action(cx, |_: &TogglePanel, _, cx| toggle(PANEL, cx));
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    shell.bind_keys(
        cx,
        &[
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

fn toggle(part: &str, cx: &mut App) {
    let shown = is_hidden(cx, part);
    let _group = tracing::info_span!("workbench-toggle", part, shown).entered();
    if empty_now(cx, &NodeId::parse(part).unwrap(), Emptiness::Remembered) {
        tracing::info!("the anchor is empty");
    }
    Extension::shell().set_hidden(cx, part, !shown);
    tracing::debug!(shown = !is_hidden(cx, part), "visibility updated");
}

pub(super) fn record_resize(
    split: &NodeId,
    nodes: &[NodeId],
    preferred: &[Option<Pixels>],
    resized: yard_ui::Resized,
    rem_size: Pixels,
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
            Extension::shell().set_hidden(cx, part.as_str(), true);
            continue;
        }
        if let yard_ui::AxisSize::Fixed(size) = size
            && sash_size(part).is_some()
            && Some(size) != *preferred
        {
            record_size(
                split,
                part,
                Some(Rems(f32::from(size) / f32::from(rem_size))),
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
