use super::*;

pub(super) enum PaneAction {
    Split(DropZone),
    MoveTab(DropZone),
    Resize(Axis, Pixels),
    Reset,
}

pub(super) fn run(
    state: &Rc<RefCell<WindowState>>,
    action: PaneAction,
    node: &NodeId,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), &'static str> {
    if state.borrow().zoomed.is_some() {
        return Err("a node is zoomed");
    }
    match action {
        PaneAction::Split(edge) => move_tab(state, node, edge, false, window, cx),
        PaneAction::MoveTab(edge) => move_tab(state, node, edge, true, window, cx),
        PaneAction::Resize(axis, amount) => resize(state, node, axis, amount, cx),
        PaneAction::Reset => reset(state, node, window, cx),
    }
}

fn move_tab(
    state: &Rc<RefCell<WindowState>>,
    node: &NodeId,
    edge: DropZone,
    to_neighbour: bool,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), &'static str> {
    let tabs = tabs_around(&state.borrow(), node, cx).ok_or("no tabs container holds it")?;
    let source = tabs.read(cx);
    let tab = source.selected.clone().ok_or("no selected tab")?;
    let from_bar = node == &source.node;
    let target = if to_neighbour {
        let state = state.borrow();
        let bounds = state
            .nodes
            .bounds(&source.node)
            .ok_or("no bounds for the tabs container")?;
        match neighbour(&state, edge, bounds, window, cx).0 {
            Some(Neighbour::Node(other)) => tabs_around(&state, &other, cx)
                .filter(|target| {
                    let tree = state.tree.borrow();
                    !has_ancestor(tree.current(), &source.node, target.read(cx).node.as_str())
                })
                .and_then(|tabs| tabs.read(cx).selected.clone()),
            _ => None,
        }
    } else {
        None
    };
    let (shown, zone) = match target {
        Some(other) => (other, DropZone::Center),
        None if source.last_shown.len() < 2 => return Err("no other shown tab would remain"),
        None => (tab.clone(), edge),
    };
    let user_layer_len = || state.borrow().tree.borrow().user_layer().len();
    let before = user_layer_len();
    drop_on_zone(cx, window, &tab, &shown, zone);
    if user_layer_len() == before {
        return Err("the layout rules refused the drop");
    }
    // The old container must not pass focus to the replacement tab on its next draw.
    tabs.update(cx, |tabs, _| tabs.drawn = None);
    if from_bar && let Some(focus) = state.borrow().nodes.focus(&tab) {
        focus.handle.focus(window, cx);
    }
    Ok(())
}

fn splits_around(state: &WindowState, node: &NodeId, cx: &App) -> Vec<(Entity<Split>, usize)> {
    let layers = state.tree.borrow();
    let mut child = node.clone();
    let mut splits = Vec::new();
    while let Some((parent, ..)) = current_location(layers.current(), &child) {
        if let Some(entity) = state
            .splits
            .iter()
            .filter_map(WeakEntity::upgrade)
            .find(|entity| entity.read(cx).node == parent)
            && let Some(index) = entity
                .read(cx)
                .shown_nodes
                .iter()
                .position(|id| id == &child)
        {
            splits.push((entity, index));
        }
        child = parent;
    }
    splits
}

fn resize(
    state: &Rc<RefCell<WindowState>>,
    node: &NodeId,
    axis: Axis,
    amount: Pixels,
    cx: &mut App,
) -> Result<(), &'static str> {
    let splits = splits_around(&state.borrow(), node, cx);
    for (entity, index) in splits {
        let split = entity.read(cx);
        if split.axis != axis
            || split
                .shown_shares
                .borrow()
                .iter()
                .filter(|child| !child.collapsed)
                .count()
                < 2
        {
            continue;
        }
        let bounds = |id| {
            state
                .borrow()
                .nodes
                .bounds(id)
                .ok_or("no bounds for the split")
        };
        let resized = yard_ui::resize_axis_child(
            &split.shown_shares.borrow(),
            index,
            axis,
            bounds(&split.node)?,
            bounds(&split.shown_nodes[index])?,
            amount,
        )
        .ok_or("no room to resize")?;
        record_resize(
            state,
            &split.node.clone(),
            &split.shown_nodes.clone(),
            &split.preferred_sizes(),
            resized,
            cx,
        );
        return Ok(());
    }
    Err(match axis {
        Axis::Horizontal => "no row to resize",
        Axis::Vertical => "no column to resize",
    })
}

fn reset(
    state: &Rc<RefCell<WindowState>>,
    node: &NodeId,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), &'static str> {
    let mut operations = Vec::new();
    let mut reset_copies = false;
    let splits = splits_around(&state.borrow(), node, cx);
    for (entity, _) in splits {
        let split = entity.read(cx);
        if !split
            .shown_shares
            .borrow()
            .iter()
            .any(|child| matches!(child.size, yard_ui::AxisSize::Flex(share) if share != 1.))
        {
            continue;
        }
        if split
            .shown_nodes
            .iter()
            .any(|node| is_copy_id(node.as_str()))
        {
            record_resize(
                state,
                &split.node.clone(),
                &split.shown_nodes.clone(),
                &[],
                yard_ui::Resized::Reset,
                cx,
            );
            reset_copies = true;
        } else {
            operations.push(Operation::SetProps {
                node: split.node.clone(),
                props: reset_shares(),
            });
        }
    }
    if !operations.is_empty() {
        apply_layout_batch(
            state,
            cx,
            Some(window),
            operations,
            &tracing::Span::current(),
        );
    } else if !reset_copies {
        return Err("no changed sizes");
    }
    Ok(())
}
