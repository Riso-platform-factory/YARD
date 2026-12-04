use gpui::{Action, App};
use yard_keymap::{BindingSource, BindingSpec};

pub(crate) const KEY_CONTEXT: &str = "YardTreeView";

gpui::actions!(
    yard_tree_view,
    [
        ActivateTreeNode,
        SelectTreeNode,
        ResetTreeSearch,
        SelectAllTreeNodes
    ]
);

#[derive(
    Clone, Debug, Default, PartialEq, gpui::Action, serde::Deserialize, schemars::JsonSchema,
)]
#[action(namespace = yard_tree_view)]
pub(crate) struct MoveTreeCursor {
    pub(crate) movement: Movement,
    #[serde(default)]
    pub(crate) extend: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Movement {
    #[default]
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    First,
    Last,
}

pub(super) fn bind_keys(cx: &mut App) {
    use Movement::*;

    let binding = |key, action: Box<dyn Action>| {
        BindingSpec::new(key, action, Some(KEY_CONTEXT), BindingSource::Ui)
    };
    let mut movements = vec![
        ("up", Up, false),
        ("down", Down, false),
        ("shift-up", Up, true),
        ("shift-down", Down, true),
        ("left", Left, false),
        ("right", Right, false),
        ("pageup", PageUp, false),
        ("pagedown", PageDown, false),
        ("shift-pageup", PageUp, true),
        ("shift-pagedown", PageDown, true),
        ("home", First, false),
        ("end", Last, false),
        ("shift-home", First, true),
        ("shift-end", Last, true),
        ("ctrl-home", First, false),
        ("ctrl-end", Last, false),
    ];
    let select_all = if cfg!(target_os = "macos") {
        movements.extend([("cmd-up", First, false), ("cmd-down", Last, false)]);
        "cmd-a"
    } else {
        "ctrl-a"
    };
    let mut bindings: Vec<_> = movements
        .into_iter()
        .map(|(key, movement, extend)| binding(key, Box::new(MoveTreeCursor { movement, extend })))
        .collect();
    bindings.extend([
        binding("enter", Box::new(ActivateTreeNode)),
        binding("space", Box::new(SelectTreeNode)),
        binding("escape", Box::new(ResetTreeSearch)),
        binding(select_all, Box::new(SelectAllTreeNodes)),
    ]);
    yard_keymap::register_bindings(cx, bindings);
}
