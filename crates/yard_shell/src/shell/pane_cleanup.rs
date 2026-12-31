use super::*;

/// Only the path the user emptied is eligible. An older saved layout may
/// contain other empty panes, and an extension may have reused a dropped id.
fn added_by_shell<'a>(layers: &'a Layers, id: &NodeId) -> Option<&'a str> {
    layers
        .user_layer()
        .iter()
        .rev()
        .find_map(|op| match op {
            Operation::Add { node, .. } if &node.id == id => Some(node),
            _ => None,
        })
        .filter(|node| node.extension == "yard")
        .map(|node| node.component.as_str())
}

pub(super) fn plan(
    layers: &Layers,
    mut operations: Vec<Operation>,
    check: impl Fn(&Tree, &Operation) -> Result<(), RuleError>,
) -> Result<Vec<Operation>, yard_layout::Refusal<RuleError>> {
    // The last step of a split moves the dragged tab.
    let (_, tab) = layout_operation(operations.last().unwrap());
    let Some((pane, _, _, 1)) = current_location(layers.current(), tab) else {
        return Ok(operations);
    };
    if added_by_shell(layers, &pane) != Some("yard.tabs") {
        return Ok(operations);
    }

    // The drop can itself wrap a sibling or add one. Inspect its result
    // without publishing views, recording successes or changing the live layer.
    let mut preview = Layers::new(layers.current().clone());
    preview.apply_all(operations.clone(), check)?;
    let tree = preview.current();
    if tree.slots(&pane).any(|(_, children)| !children.is_empty()) {
        return Ok(operations);
    }
    operations.push(Operation::Remove { node: pane.clone() });

    let Some((mut split, _, _, 2)) = current_location(tree, &pane) else {
        return Ok(operations);
    };
    let Some(survivor) = tree
        .slots(&split)
        .flat_map(|(_, children)| children)
        .find(|child| child.id != pane)
        .map(|child| child.id.clone())
    else {
        return Ok(operations);
    };
    while matches!(
        added_by_shell(layers, &split),
        Some("yard.row" | "yard.column")
    ) {
        let Some((parent, slot, index, count)) = current_location(tree, &split) else {
            break;
        };
        operations.push(Operation::Move {
            node: survivor.clone(),
            parent: parent.clone(),
            slot,
            at: Position::Index(index),
        });
        if let Some(props) = transfer_size(tree, &parent, &split, &survivor) {
            operations.push(Operation::SetProps {
                node: parent.clone(),
                props,
            });
        }
        operations.push(Operation::Remove { node: split });
        if count != 1 {
            break;
        }
        split = parent;
    }
    Ok(operations)
}

fn transfer_size(tree: &Tree, parent: &NodeId, split: &NodeId, survivor: &NodeId) -> Option<Props> {
    let parent = node_of(tree, parent)?;
    if !matches!(parent.component.as_str(), "yard.row" | "yard.column") {
        return None;
    }
    let mut patch = Props::new();
    let keys = ["shares", "sizes"];
    if !keys.iter().any(|key| {
        parent
            .props
            .get(*key)
            .is_some_and(|entries| entries.get(split.as_str()).is_some())
    }) {
        return None;
    }
    for key in keys {
        if let Some(entries) = parent.props.get(key).and_then(serde_json::Value::as_object) {
            let mut updated = entries.clone();
            updated.remove(survivor.as_str());
            if let Some(value) = updated.remove(split.as_str()) {
                updated.insert(survivor.to_string(), value);
            }
            if updated != *entries {
                patch.insert(key.into(), serde_json::Value::Object(updated));
            }
        }
    }
    Some(patch)
}
